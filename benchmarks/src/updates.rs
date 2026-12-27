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
    Patch(Changes, Storage),
}

#[derive(Clone, Copy)]
enum Changes {
    Discover,
    Known,
    Capped,
}

#[derive(Clone, Copy)]
enum Storage {
    Fresh,
    Reuse,
}

const TRANSFERS: [(&str, Transfer); 8] = {
    use Changes::*;
    use Storage::*;
    use Transfer::Patch;
    [
        ("json", Transfer::Json),
        ("postcard", Transfer::Postcard),
        ("general", Transfer::General),
        ("delta", Patch(Discover, Fresh)),
        ("delta_reuse", Patch(Discover, Reuse)),
        ("known_delta", Patch(Known, Fresh)),
        ("known_delta_reuse", Patch(Known, Reuse)),
        ("capped", Patch(Capped, Fresh)),
    ]
};

struct Page<'a> {
    source: &'a Snapshot<Owned>,
    target: &'a Snapshot<Owned>,
    changes: &'a [usize],
    client: Vec<Owned>,
    spare: Vec<Owned>,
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
            Transfer::Patch(changes, storage) => {
                let next = base.revision() + 1;
                let patch = match changes {
                    Changes::Known => {
                        Delta::encode_known(base, next, rows, black_box(self.changes)).map(Some)
                    }
                    // Illustrative application budget. The library imposes no fraction.
                    Changes::Capped => Delta::encode_if_sparse(base, next, rows, rows.len() / 8),
                    Changes::Discover => Delta::encode(base, next, rows).map(Some),
                }
                .unwrap();
                if let Some(message) = patch {
                    let mut client = Snapshot::new(
                        base.stream(),
                        base.revision(),
                        std::mem::take(&mut self.client),
                    );
                    match storage {
                        Storage::Fresh => client.apply(black_box(&message)),
                        Storage::Reuse => {
                            client.apply_reusing(black_box(&message), &mut self.spare)
                        }
                    }
                    .unwrap();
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
    for scenario in ["unchanged", "one_changed", "all_changed"] {
        let changes: Vec<usize> = match scenario {
            "unchanged" => vec![],
            "one_changed" => vec![count / 2],
            _ if count == 1 => continue,
            _ => (0..count).collect(),
        };
        compare(study, rows, scenario, &changes);
    }
}

/// Discovering the first change over budget can cost a partial or full scan.
/// Use the same cases and preflight checks as the standard update study.
pub(super) fn sweep(study: &Study) {
    const N: usize = 200;
    let input = super::source(N);
    let json = serde_json::to_vec(&super::project(&input)).unwrap();
    let rows: Vec<Owned> = serde_json::from_slice(&json).unwrap();
    let mut counts = [
        0, 1, 4, 8, 12, 16, 20, 24, 25, 26, 28, 32, 36, 40, 48, 56, 64, 80, 100, 150, N,
    ];
    if study.trial % 2 == 0 {
        counts.reverse();
    }
    let offset = study.trial.wrapping_mul(7) % counts.len();
    counts.rotate_left(offset);
    for k in counts {
        // Visit the midpoint of each of k equal intervals. The empty range
        // never evaluates the division when k is zero.
        let spread: Vec<_> = (0..k).map(|i| (2 * i + 1) * N / (2 * k)).collect();
        compare(study, &rows, &format!("spread_{k}"), &spread);
        if k != 0 && k != N {
            let first: Vec<_> = (0..k).collect();
            let last: Vec<_> = (N - k..N).collect();
            compare(study, &rows, &format!("first_{k}"), &first);
            compare(study, &rows, &format!("last_{k}"), &last);
        }
    }
}

fn compare(study: &Study, rows: &[Owned], scenario: &str, changes: &[usize]) {
    let count = rows.len();
    let original = Snapshot::new(421, 5, rows.to_vec());
    let mut next = rows.to_vec();
    for &i in changes {
        next[i].secondary = 1.0;
    }
    let replacement = Snapshot::new(421, 5, next);
    let mut cases = Vec::new();
    for (name, how) in TRANSFERS {
        let mut page = Page {
            source: &original,
            target: &replacement,
            changes,
            client: rows.to_vec(),
            spare: Vec::new(),
        };
        let bytes = page.refresh(how);
        if matches!(how, Transfer::Patch(Changes::Capped, _)) {
            let expected = if changes.len() <= count / 8 {
                Delta::encode_known(&original, 6, replacement.rows(), changes).unwrap()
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

#[test]
fn refresh_roundtrips_an_independent_client_in_both_directions() {
    let source = super::source(16);
    let json = serde_json::to_vec(&super::project(&source)).unwrap();
    let rows: Vec<Owned> = serde_json::from_slice(&json).unwrap();
    let mut changed = rows.clone();
    changed[7].secondary = 1.0;
    let a = Snapshot::new(7, 1, rows);
    let b = Snapshot::new(7, 1, changed);
    for (_, how) in TRANSFERS {
        let mut page = Page {
            source: &a,
            target: &b,
            changes: &[7],
            client: a.rows().to_vec(),
            spare: Vec::new(),
        };
        let bytes = page.refresh(how);
        assert_eq!(page.client, b.rows());
        assert_eq!(page.refresh(how), bytes);
        assert_eq!(page.client, a.rows());
    }
}
