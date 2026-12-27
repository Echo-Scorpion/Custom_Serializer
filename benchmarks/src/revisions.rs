//! Known-position transfers from a complete, already authorized revision.
//! All senders see the same indices and values. Time just the packet writes,
//! with capture cost in the pages study and consumer checks outside the timer.
use super::{Batch, Format};
use crate::shared::{case, project, source, Item, Study};
use custom_serializer::{Checkpoint, Delta, General, Limits, Snapshot};
use std::hint::black_box;

const STREAM: u64 = (1 << 62) + 741;
const BASE: u64 = (1 << 57) + 325;
const NEXT: u64 = BASE + 1;

// JSON and Postcard carry the same identities, row count, target positions
// and replacement records. These controls are for Rust-to-Rust transfer.
type Head<'a> = (u64, u64, u64, usize, &'a [usize]);
struct ChangeSet<'a> {
    count: usize,
    positions: &'a [usize],
    rows: &'a [Item<'a>],
    changes: &'a [(usize, Item<'a>)],
}

impl ChangeSet<'_> {
    fn header(&self) -> Head<'_> {
        (STREAM, BASE, NEXT, self.count, self.positions)
    }
    fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            stream: STREAM,
            revision: BASE,
            count: self.count,
        }
    }

    fn fresh(&self, fmt: Format, out: &mut Vec<u8>) {
        match fmt {
            Format::Json => {
                out.clear();
                serde_json::to_writer(out, &(self.header(), self.rows)).unwrap();
            }
            Format::Postcard => {
                let written = postcard::to_slice(&(self.header(), self.rows), out).unwrap();
                black_box(written);
            }
            Format::General => Delta::encode_changes_into(
                self.checkpoint(),
                NEXT,
                self.changes,
                out,
                Limits::default(),
            )
            .unwrap(),
            Format::Compact => unreachable!(),
        }
    }

    fn prepared(&self, batch: &Batch, out: &mut Vec<u8>) {
        match batch {
            Batch::Wire(values) => values
                .select(self.positions)
                .unwrap()
                .delta(self.checkpoint(), NEXT, self.positions)
                .unwrap()
                .write_into(out)
                .unwrap(),
            Batch::Control(parts) => {
                out.clear();
                if parts.json {
                    out.push(b'[');
                    serde_json::to_writer(&mut *out, &self.header()).unwrap();
                    out.push(b',');
                } else {
                    *out = postcard::to_extend(&self.header(), std::mem::take(out)).unwrap();
                }
                parts.append_selection(self.positions, out);
                if parts.json {
                    out.push(b']');
                }
            }
        }
    }

    fn verify(&self, fmt: Format, previous: &[Item<'_>], current: &[Item<'_>]) -> Vec<u8> {
        let tuple = (self.header(), self.rows);
        let reference = match fmt {
            Format::Json => serde_json::to_vec(&tuple).unwrap(),
            Format::Postcard => postcard::to_allocvec(&tuple).unwrap(),
            Format::General => {
                Delta::encode_changes(self.checkpoint(), NEXT, self.changes).unwrap()
            }
            Format::Compact => unreachable!(),
        };
        if matches!(fmt, Format::General) {
            let mut snapshot = Snapshot::new(STREAM, BASE, previous.to_vec());
            assert_eq!(snapshot.apply(&reference).unwrap(), self.changes.len());
            assert_eq!(snapshot.revision(), NEXT);
            assert_eq!(
                General::encode(snapshot.rows()).unwrap(),
                General::encode(current).unwrap()
            );
        } else {
            type Data = (
                (u64, u64, u64, usize, Vec<usize>),
                Vec<crate::shared::Owned>,
            );
            let ((stream, base, revision, count, positions), replacements): Data =
                if matches!(fmt, Format::Json) {
                    serde_json::from_slice(&reference).unwrap()
                } else {
                    postcard::from_bytes(&reference).unwrap()
                };
            assert_eq!(
                (stream, base, revision, count, &positions[..]),
                self.header()
            );
            let mut rows =
                General::decode::<crate::shared::Owned>(&General::encode(previous).unwrap())
                    .unwrap();
            assert_eq!(positions.len(), replacements.len());
            for (i, row) in positions.into_iter().zip(replacements) {
                rows[i] = row;
            }
            assert_eq!(
                General::encode(&rows).unwrap(),
                General::encode(current).unwrap()
            );
        }
        reference
    }
}

pub(super) fn exercise(study: &Study, n: usize) {
    let input = source(n);
    let previous = project(&input);
    for (fraction, step) in [("none", 0), ("sparse", 100), ("tenth", 10), ("all", 1)] {
        if n == 1 && step > 1 {
            continue;
        }
        let positions: Vec<usize> = if step == 0 {
            Vec::new()
        } else {
            (0..n).step_by(step).collect()
        };
        let mut rows = previous.clone();
        let mut updates = Vec::new();
        let mut changes = Vec::new();
        for &i in &positions {
            rows[i].secondary += 1.25;
            updates.push(rows[i].clone());
            changes.push((i, rows[i].clone()));
        }
        let request = ChangeSet {
            count: n,
            positions: &positions,
            rows: &updates,
            changes: &changes,
        };
        let request = &request;
        let mut fresh = Vec::new();
        let mut reused = Vec::new();
        for fmt in [Format::Json, Format::Postcard, Format::General] {
            let expected = request.verify(fmt, &previous, &rows);
            let size = expected.len();
            let batch = fmt.prepare(&rows);
            let mut buffer = vec![0; size];
            request.fresh(fmt, &mut buffer);
            assert_eq!(buffer, expected);
            fresh.push(case(fmt.name(), size, move || {
                black_box(request).fresh(fmt, &mut buffer);
                black_box(&buffer);
            }));
            let mut out = Vec::with_capacity(size);
            request.prepared(&batch, &mut out);
            assert_eq!(out, expected);
            reused.push(case(fmt.name(), size, move || {
                black_box(request).prepared(&batch, &mut out);
                black_box(&out);
            }));
        }
        study.time(n, "revisions", &format!("fresh_{fraction}"), fresh);
        study.time(n, "revisions", &format!("select_{fraction}"), reused);
    }
}
