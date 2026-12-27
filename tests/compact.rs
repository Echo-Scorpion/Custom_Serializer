#![cfg(all(feature = "derive", feature = "compact"))]
use custom_serializer::{Compact, General, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 82, version = 3)]
struct Counters {
    #[field(id = 1)]
    odd: i64,
    #[field(id = 2)]
    even: u64,
    #[field(id = 3)]
    name: String,
}

#[test]
fn compact_keeps_extremes_and_rejects_ambiguous_numbers() {
    let small = Counters {
        odd: -2,
        even: 128,
        name: "cat".into(),
    };
    let a = Compact::encode(core::slice::from_ref(&small)).unwrap();
    assert_eq!(&a[60..], &[3, 128, 1, 3, 99, 97, 116]);
    assert!(
        a.len()
            < General::encode(core::slice::from_ref(&small))
                .unwrap()
                .len()
    );
    let input = [
        small,
        Counters {
            odd: i64::MIN,
            even: u64::MAX,
            name: "🫛".repeat(60),
        },
    ];
    let bytes = Compact::encode(&input).unwrap();
    assert_eq!(Compact::decode::<Counters>(&bytes).unwrap(), input);
    let mut bad = a;
    bad[61..63].copy_from_slice(&[128, 0]);
    assert!(Compact::decode::<Counters>(&bad).is_err());
    let mut overflow = bytes;
    overflow[60..70].fill(255);
    assert!(Compact::decode::<Counters>(&overflow).is_err());
}
