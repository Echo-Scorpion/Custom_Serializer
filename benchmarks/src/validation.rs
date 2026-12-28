//! Complete checked reads that discard values after each record. The mixed
//! control borrows its text in all three formats. The other cases isolate
//! fixed-width runs that have distinct validation rules.
use crate::shared::{case, project, source, Study};
use custom_serializer::{Error, General, Limits, Record, Template};
use serde::de::{Deserializer, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::{fmt, hint::black_box, marker::PhantomData};

#[derive(Serialize, Deserialize, Record, PartialEq, Debug)]
#[record(id = 61, version = 1)]
struct Ledger {
    #[field(id = 1)]
    period: u16,
    #[field(id = 2)]
    account: u32,
    #[field(id = 3)]
    debit: u64,
    #[field(id = 4)]
    credit: u64,
    #[field(id = 5)]
    balance: i64,
    #[field(id = 6)]
    sequence: u32,
    #[field(id = 7)]
    batch: u32,
    #[field(id = 8)]
    line: u16,
}

#[derive(Serialize, Deserialize, Record, Debug, PartialEq)]
#[record(id = 62, version = 1)]
struct Quantities {
    #[field(id = 1)]
    needed: f64,
    #[field(id = 2)]
    on_hand: f64,
    #[field(id = 3)]
    reserved: f64,
    #[field(id = 4)]
    ordered: f64,
    #[field(id = 5)]
    received: f64,
    #[field(id = 6)]
    released: f64,
    #[field(id = 7)]
    available: f64,
    #[field(id = 8)]
    change: f64,
}

#[derive(Serialize, Deserialize, Record, Debug, PartialEq)]
#[record(id = 63, version = 1)]
struct Flags {
    #[field(id = 1)]
    active: bool,
    #[field(id = 2)]
    locked: bool,
    #[field(id = 3)]
    approved: bool,
    #[field(id = 4)]
    closed: bool,
    #[field(id = 5)]
    reviewed: bool,
    #[field(id = 6)]
    supplied: bool,
    #[field(id = 7)]
    counted: bool,
    #[field(id = 8)]
    held: bool,
}

// Avoid giving General an advantage from a full-vector allocation in the
// controls. Consume and validate each sequence with a single deserializer.
struct Count<T>(usize, PhantomData<T>);
impl<'de, T: Deserialize<'de>> Visitor<'de> for Count<T> {
    type Value = Self;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a sequence of records")
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut items: A) -> Result<Self, A::Error> {
        while items.next_element::<T>()?.is_some() {
            self.0 += 1;
        }
        Ok(self)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Count<T> {
    fn deserialize<D: Deserializer<'de>>(reader: D) -> Result<Self, D::Error> {
        reader.deserialize_seq(Count(0, PhantomData))
    }
}

fn measure<'a, T>(
    study: &Study,
    shape: &str,
    rows: &[T],
    json: &'a [u8],
    postcard: &'a [u8],
    frame: &'a [u8],
) where
    T: Record<'a> + Deserialize<'a> + PartialEq + fmt::Debug,
{
    let n = rows.len();
    let schema = General::encode::<T>(&[]).unwrap();
    let template = Template::from_bytes(&schema).unwrap();
    let limits = Limits::portable();
    let via_json = || {
        serde_json::from_slice::<Count<T>>(black_box(json))
            .unwrap()
            .0
    };
    let via_postcard = || {
        let (read, tail) = postcard::take_from_bytes::<Count<T>>(black_box(postcard)).unwrap();
        assert!(tail.is_empty());
        read.0
    };
    let typed = || {
        let iter = custom_serializer::rows_with_limits::<T>(black_box(frame), limits).unwrap();
        iter.fold(0, |count, item| {
            item.unwrap();
            count + 1
        })
    };
    let callback = || {
        let mut seen = 0;
        template
            .try_decode::<Error>(black_box(frame), limits, |_| {
                seen += 1;
                Ok(())
            })
            .unwrap();
        seen
    };
    let verify = || template.validate_frame(black_box(frame), limits).unwrap();
    let compile = || {
        Template::from_bytes(black_box(&schema))
            .unwrap()
            .validate_frame(black_box(frame), limits)
            .unwrap()
    };
    let mut offsets = Vec::new();
    let mut index = || {
        let count = template
            .index_frame_into(black_box(frame), &mut offsets, &limits)
            .unwrap()
            .len();
        black_box(&offsets);
        count
    };
    assert_eq!(serde_json::from_slice::<Vec<T>>(json).unwrap(), rows);
    let (decoded, tail) = postcard::take_from_bytes::<Vec<T>>(postcard).unwrap();
    assert!(tail.is_empty());
    assert_eq!(decoded, rows);
    assert_eq!(General::decode::<T>(frame).unwrap(), rows);
    assert_eq!(
        [
            via_json(),
            via_postcard(),
            typed(),
            callback(),
            verify(),
            index(),
            compile()
        ],
        [n; 7]
    );
    study.time(
        n,
        "validation",
        shape,
        vec![
            case("json", json.len(), via_json),
            case("postcard", postcard.len(), via_postcard),
            case("general", frame.len(), typed),
            case("dynamic", frame.len(), callback),
            case("check", frame.len(), verify),
            case("offsets", frame.len(), index),
            case("compile", frame.len(), compile),
        ],
    );
}

pub(super) fn run(study: &Study, n: usize) {
    macro_rules! trial {
        ($name:literal,$records:expr) => {{
            let rows = $records;
            let json = serde_json::to_vec(&rows).unwrap();
            let card = postcard::to_allocvec(&rows).unwrap();
            let frame = General::encode(&rows).unwrap();
            measure(study, $name, &rows, &json, &card, &frame)
        }};
    }
    let input = source(n);
    trial!("mixed", project(&input));
    trial!(
        "ledger",
        (0..n)
            .map(|i| Ledger {
                period: (i % 12 + 1) as u16,
                account: (i % 701 + 10) as u32,
                debit: i as u64 * 17,
                credit: i as u64 * 5 + 63,
                balance: i as i64 * 12 - 63,
                sequence: i as u32,
                batch: (i / 50) as u32,
                line: (i % 50) as u16
            })
            .collect::<Vec<_>>()
    );
    trial!(
        "floats",
        (0..n)
            .map(|i| {
                let q = i as f64 * 0.125;
                Quantities {
                    needed: q,
                    on_hand: q + 0.25,
                    reserved: q / 2.0,
                    ordered: q + 5.0,
                    received: -q,
                    released: q / 4.0,
                    available: q - 9.5,
                    change: q * 2.0,
                }
            })
            .collect::<Vec<_>>()
    );
    trial!(
        "flags",
        (0..n)
            .map(|i| Flags {
                active: i % 2 == 0,
                locked: i % 3 == 0,
                approved: i % 5 == 0,
                closed: i % 7 == 0,
                reviewed: i % 11 == 0,
                supplied: i % 13 == 0,
                counted: i % 17 == 0,
                held: i % 19 == 0
            })
            .collect::<Vec<_>>()
    );
}

#[test]
fn all_readers_validate_identical_sequences() {
    for n in [1, 200] {
        run(&Study::new(true, false), n);
    }
}
