#![cfg(feature = "derive")]

use custom_serializer::{Adapter, Error, General, Kind, Record, Result, Value};
use std::cell::Cell;

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
}

struct Count;
impl<'a> Adapter<'a, u32> for Count {
    const KIND: Kind = Kind::U32;
    const TAG: u32 = 17;

    fn as_value(n: &u32) -> Result<Value<'_>> {
        Ok(Value::U32(*n))
    }

    fn from_value(v: Value<'a>) -> Result<u32> {
        READS.set(READS.get() + 1);
        match v {
            Value::U32(n) => Ok(n),
            _ => Err(Error::SchemaMismatch),
        }
    }
}

#[derive(Record, Clone, Debug, PartialEq)]
#[record(id = 65, version = 1)]
struct Row {
    #[field(id = 1, with = Count)]
    number: u32,
}

fn rows() -> Vec<Row> {
    (0..4096).map(|number| Row { number }).collect()
}

fn check(mut iter: impl DoubleEndedIterator<Item = Result<Row>> + ExactSizeIterator) {
    READS.set(0);
    assert_eq!(iter.nth(2000).unwrap().unwrap().number, 2000);
    assert_eq!(READS.get(), 1);
    assert_eq!(iter.nth_back(1000).unwrap().unwrap().number, 3095);
    assert_eq!(READS.get(), 2);
    assert_eq!(iter.len(), 1094);
    assert_eq!(iter.next_back().unwrap().unwrap().number, 3094);
    assert_eq!(iter.next().unwrap().unwrap().number, 2001);
    assert_eq!(READS.get(), 4);
    assert!(iter.nth(usize::MAX).is_none());
    assert_eq!(iter.len(), 0);
    assert!(iter.next_back().is_none());
    assert_eq!(READS.get(), 4);
}

#[test]
fn row_index_only_converts_requested_positions() {
    let bytes = General::encode(&rows()).unwrap();
    let index = General::index::<Row>(&bytes).unwrap();
    check(index.iter());
    READS.set(0);
    assert!(index.iter().nth_back(4096).is_none());
    assert_eq!(READS.get(), 0);
}

#[test]
fn prepared_only_converts_requested_positions() {
    let batch = General::prepare(&rows()).unwrap();
    check(batch.records::<Row>().unwrap());
    #[cfg(feature = "compact")]
    {
        use custom_serializer::Compact;
        let compact = Compact::prepare(&rows()).unwrap();
        check(compact.records::<Row>().unwrap());
        let index = Compact::index::<Row>(compact.as_bytes()).unwrap();
        check(index.iter());
    }
}

#[cfg(all(feature = "bindings", feature = "delta"))]
#[test]
fn changes_jump_to_the_requested_pair_before_decoding() {
    use custom_serializer::{Delta, Layout, Limits, Snapshot, Template};
    let original = Snapshot::new(77, 12, rows());
    let template = Template::from_bytes(&General::encode::<Row>(&[]).unwrap()).unwrap();
    let bytes = original.encode(Layout::General).unwrap();
    let mut live = template
        .open_snapshot(77, &bytes, Limits::portable())
        .unwrap();
    let mut next = rows();
    for line in next.iter_mut().step_by(2) {
        line.number += 10000;
    }
    let patch = Delta::encode(&original, 14, &next).unwrap();
    let full = Snapshot::new(77, 15, rows())
        .encode(Layout::General)
        .unwrap();
    for (message, sparse) in [(&patch, true), (&full, false)] {
        live.refresh_checked(message, |pending| {
            READS.set(0);
            let mut changes = pending.changes::<Row>()?;
            let (i, old, new) = changes.nth(500).unwrap()?;
            assert_eq!(i, if sparse { 1000 } else { 500 });
            let offset = if sparse { 0 } else { 10000 };
            assert_eq!(old.number, i as u32 + offset);
            assert_eq!(new.number, i as u32 + 10000 - offset);
            assert_eq!(READS.get(), 2);
            let (j, _, _) = changes.nth_back(10).unwrap()?;
            assert_eq!(j, if sparse { 4074 } else { 4085 });
            assert_eq!(READS.get(), 4);
            assert!(changes.nth_back(usize::MAX).is_none());
            assert_eq!(changes.len(), 0);
            assert_eq!(READS.get(), 4);
            Ok(())
        })
        .unwrap();
    }
}
