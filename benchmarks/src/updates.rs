//! One request with a sender snapshot and an existing independent client page.
//! Alternate the page contents so a stale or no-op receiver cannot pass preflight.
use super::{case, Owned, Study};
use custom_serializer::{Delta, General, Snapshot};
use serde::Deserialize;
use std::hint::black_box;

#[derive(Clone, Copy)]
enum Transfer {
    Json,
    Postcard,
    General,
    Discover,
    Known,
    Capped,
}

struct Page<'a> {
    source: &'a Snapshot<Owned>,
    target: &'a Snapshot<Owned>,
    changes: &'a [usize],
    client: Vec<Owned>,
}

fn replace(client: &mut Vec<Owned>, rows: &[Owned]) -> usize {
    let message = General::encode(rows).unwrap();
    General::decode_into(black_box(&message), client).unwrap();
    message.len()
}

impl Page<'_> {
    /// Each request starts with a fresh revision pair. Allocation, encoding,
    /// full validation, applying the result and dropping the message are timed.
    fn refresh(&mut self, how: Transfer) -> usize {
        let base = black_box(self.source);
        let rows = black_box(self.target.rows());
        let len = match how {
            Transfer::Json => {
                let message = serde_json::to_vec(rows).unwrap();
                let mut de = serde_json::Deserializer::from_slice(black_box(&message));
                Vec::<Owned>::deserialize_in_place(&mut de, &mut self.client).unwrap();
                de.end().unwrap();
                message.len()
            }
            Transfer::Postcard => {
                let message = postcard::to_allocvec(rows).unwrap();
                let mut de = postcard::Deserializer::from_bytes(black_box(&message));
                Vec::<Owned>::deserialize_in_place(&mut de, &mut self.client).unwrap();
                assert!(de.finalize().unwrap().is_empty());
                message.len()
            }
            Transfer::General => replace(&mut self.client, rows),
            Transfer::Discover | Transfer::Known | Transfer::Capped => {
                let next = base.revision() + 1;
                let patch = match how {
                    Transfer::Known => {
                        Delta::encode_known(base, next, rows, black_box(self.changes)).map(Some)
                    }
                    // Illustrative application budget. The library imposes no fraction.
                    Transfer::Capped => Delta::encode_if_sparse(base, next, rows, rows.len() / 8),
                    _ => Delta::encode(base, next, rows).map(Some),
                }
                .unwrap();
                if let Some(message) = patch {
                    let mut client = Snapshot::new(
                        base.stream(),
                        base.revision(),
                        std::mem::take(&mut self.client),
                    );
                    client.apply(black_box(&message)).unwrap();
                    self.client = client.into_rows();
                    message.len()
                } else {
                    replace(&mut self.client, rows)
                }
            }
        };
        std::mem::swap(&mut self.source, &mut self.target);
        black_box(self.client.as_slice());
        len
    }
}

pub(super) fn measure(study: &Study, rows: &[Owned]) {
    let count = rows.len();
    let original = Snapshot::new(421, 5, rows.to_vec());
    for scenario in ["unchanged", "one_changed", "all_changed"] {
        let changes: Vec<usize> = match scenario {
            "unchanged" => vec![],
            "one_changed" => vec![count / 2],
            _ if count == 1 => continue,
            _ => (0..count).collect(),
        };
        let mut next = rows.to_vec();
        for &i in &changes {
            next[i].secondary = 1.0;
        }
        let replacement = Snapshot::new(421, 5, next);
        let mut cases = Vec::new();
        for (name, how) in [
            ("json", Transfer::Json),
            ("postcard", Transfer::Postcard),
            ("general", Transfer::General),
            ("delta", Transfer::Discover),
            ("known_delta", Transfer::Known),
            ("capped", Transfer::Capped),
        ] {
            let mut page = Page {
                source: &original,
                target: &replacement,
                changes: &changes,
                client: rows.to_vec(),
            };
            let bytes = page.refresh(how);
            if matches!(how, Transfer::Capped) {
                let expected = if changes.len() <= count / 8 {
                    Delta::encode_known(&original, 6, replacement.rows(), &changes).unwrap()
                } else {
                    General::encode(replacement.rows()).unwrap()
                };
                assert_eq!(bytes, expected.len());
            }
            assert_eq!(page.client, replacement.rows());
            assert_eq!(bytes, page.refresh(how));
            assert_eq!(page.client, original.rows());
            cases.push(case(name, bytes, move || page.refresh(how)));
        }
        study.time(count, "update", scenario, cases);
    }
}

#[test]
fn refresh_roundtrips_an_independent_client_in_both_directions() {
    let source = super::source(16);
    let json = serde_json::to_vec(&super::project(&source)).unwrap();
    let rows: Vec<Owned> = serde_json::from_slice(&json).unwrap();
    let mut changed = rows.clone();
    changed[7].secondary = 1.0;
    let a = Snapshot::new(7, 1, rows);
    let b = Snapshot::new(7, 1, changed);
    for how in [
        Transfer::Json,
        Transfer::Postcard,
        Transfer::General,
        Transfer::Discover,
        Transfer::Known,
        Transfer::Capped,
    ] {
        let mut page = Page {
            source: &a,
            target: &b,
            changes: &[7],
            client: a.rows().to_vec(),
        };
        let bytes = page.refresh(how);
        assert_eq!(page.client, b.rows());
        assert_eq!(page.refresh(how), bytes);
        assert_eq!(page.client, a.rows());
    }
}
