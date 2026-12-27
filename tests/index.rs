#![cfg(feature = "derive")]

use custom_serializer::{General, Limits, Presence, Record, RowIndex};

#[derive(Record, Debug, PartialEq)]
#[record(id = 32, version = 4)]
struct Part<'a> {
    #[field(id = 1, max_len = 34)]
    code: &'a str,
    #[field(id = 2)]
    qty: i64,
    #[field(id = 3, max_len = 12)]
    label: Presence<&'a str>,
    #[field(id = 4)]
    ready: bool,
}

fn fixture() -> Vec<Part<'static>> {
    vec![
        Part {
            code: "A",
            qty: 0,
            label: Presence::Missing,
            ready: true,
        },
        Part {
            code: "Ж-12",
            qty: i64::MIN,
            label: Presence::Null,
            ready: false,
        },
        Part {
            code: "",
            qty: 72,
            label: Presence::Value("Ø"),
            ready: true,
        },
        Part {
            code: "⚙",
            qty: 1 << 55,
            label: Presence::Value(""),
            ready: false,
        },
    ]
}

fn check<'a>(
    raw: &'a [u8],
    index: RowIndex<'a, Part<'a>>,
    encode: impl Fn(&[Part<'_>]) -> Vec<u8>,
) {
    let rows = fixture();
    let mut spare = Vec::with_capacity(raw.len());
    for i in 0..=rows.len() {
        for j in i..=rows.len() {
            index.copy_range_into(i..j, &mut spare).unwrap();
            assert_eq!(spare, encode(&rows[i..j]));
        }
    }
    let part = index.get(1).unwrap().unwrap();
    assert!(raw.as_ptr_range().contains(&part.code.as_ptr()));
    for (actual, expected) in index.iter().rev().zip(rows.iter().rev()) {
        assert_eq!(actual.unwrap(), *expected);
    }
}

macro_rules! exercise {
    ($codec:ty,$name:ident) => {
        #[test]
        fn $name() {
            let mut raw = <$codec>::encode(&fixture()).unwrap();
            check(&raw, <$codec>::index::<Part>(&raw).unwrap(), |rows| {
                <$codec>::encode(rows).unwrap()
            });
            let limits = Limits {
                max_value_bytes: 1,
                ..Limits::default()
            };
            assert!(<$codec>::index_with_limits::<Part>(&raw, limits).is_err());
            for n in 0..raw.len() {
                assert!(<$codec>::index::<Part>(&raw[..n]).is_err());
            }
            *raw.last_mut().unwrap() = 2;
            assert!(<$codec>::index::<Part>(&raw).is_err());
        }
    };
}
exercise!(General, general);
#[cfg(feature = "compact")]
exercise!(custom_serializer::Compact, compact);
