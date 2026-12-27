//! Reading an exact one-record response, either directly or via a row vector.
//! Each path checks cardinality and returns the record itself.
mod shared;
use custom_serializer::{Columnar, Compact, Fixed, General, Record};
use serde::{Deserialize, Serialize};
use shared::{case, project, source, Inline, Item, Owned, Study};
use std::hint::black_box;

fn from_vec<T>(mut rows: Vec<T>) -> T {
    assert_eq!(rows.len(), 1);
    rows.pop().unwrap()
}

fn from_postcard<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> T {
    let (value, remainder) = postcard::take_from_bytes(bytes).unwrap();
    assert!(remainder.is_empty());
    value
}

fn one_postcard<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> T {
    // A slice, unlike a fixed-size array, carries a length in Postcard.
    let (count, body) = postcard::take_from_bytes::<usize>(bytes).unwrap();
    assert_eq!(count, 1);
    from_postcard(body)
}

struct Frames {
    json: Vec<u8>,
    postcard: Vec<u8>,
    general: Vec<u8>,
    fixed: Vec<u8>,
    compact: Vec<u8>,
    columnar: Vec<u8>,
}

impl Frames {
    fn measure_as<'a, T>(&'a self, study: &Study, owner: &str, index: usize)
    where
        T: Record<'a> + Deserialize<'a> + Serialize + std::fmt::Debug + PartialEq,
    {
        let [expected] = serde_json::from_slice::<[T; 1]>(&self.json).unwrap();
        assert_eq!(
            serde_json::to_vec(std::slice::from_ref(&expected)).unwrap(),
            self.json
        );
        let mut direct = Vec::new();
        let mut vector = Vec::new();

        // Keep both calls statically dispatched inside the timed closures.
        macro_rules! pair {
            ($field:ident, $one:expr, $batch:expr) => {{
                let bytes = self.$field.as_slice();
                let one = move || ($one)(black_box(bytes));
                let via_vec = move || from_vec(($batch)(black_box(bytes)));
                assert_eq!(one(), expected);
                assert_eq!(via_vec(), expected);
                direct.push(case(stringify!($field), bytes.len(), one));
                vector.push(case(stringify!($field), bytes.len(), via_vec));
            }};
            ($field:ident, $codec:ident) => {
                pair!(
                    $field,
                    |bytes| $codec::decode_one::<T>(bytes).unwrap(),
                    |bytes| $codec::decode::<T>(bytes).unwrap()
                );
            };
        }
        pair!(
            json,
            |bytes| {
                let [row] = serde_json::from_slice::<[T; 1]>(bytes).unwrap();
                row
            },
            |bytes| serde_json::from_slice::<Vec<T>>(bytes).unwrap()
        );
        pair!(postcard, one_postcard::<T>, from_postcard::<Vec<T>>);
        pair!(general, General);
        pair!(fixed, Fixed);
        pair!(compact, Compact);
        pair!(columnar, Columnar);

        let mut modes = [("direct", direct), ("vector", vector)];
        if study.trial % 2 == 0 {
            modes.reverse();
        }
        for (mode, cases) in modes {
            study.time(1, owner, &format!("{mode}_{index}"), cases);
        }
    }
}

fn measure(study: &Study) {
    let input = source(200);
    let page = project(&input);
    // A null order quantity, a Unicode label and an active part with larger values.
    for i in [0, 1, 191] {
        let rows = &page[i..=i];
        let frames = Frames {
            json: serde_json::to_vec(rows).unwrap(),
            postcard: postcard::to_allocvec(rows).unwrap(),
            general: General::encode(rows).unwrap(),
            fixed: Fixed::encode(rows).unwrap(),
            compact: Compact::encode(rows).unwrap(),
            columnar: Columnar::encode(rows).unwrap(),
        };
        frames.measure_as::<Item>(study, "borrow", i);
        frames.measure_as::<Inline>(study, "inline", i);
        frames.measure_as::<Owned>(study, "owned", i);
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert!(
        args.iter().all(|s| s == "--raw"),
        "the single-record study only accepts --raw"
    );
    measure(&Study::new(false, !args.is_empty()));
}

#[test]
fn each_direct_reader_matches_vector_extraction() {
    measure(&Study::new(true, false));
}
