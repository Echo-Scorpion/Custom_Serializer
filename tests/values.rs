#![cfg(feature = "derive")]
use custom_serializer::{General, Presence, Record};

#[derive(Record, PartialEq, Debug)]
#[record(id = 210, version = 3)]
struct Reading<'a> {
    #[field(id = 1)]
    name: &'a str,
    #[field(id = 2)]
    message: Option<String>,
    #[field(id = 3)]
    units: i64,
    #[field(id = 4)]
    enabled: Presence<bool>,
    #[field(id = 5)]
    amount: f64,
    #[field(id = 6)]
    image: &'a [u8],
}

#[test]
fn borrowed_views_keep_null_missing_and_values_distinct() {
    let make = |enabled, message| Reading {
        name: "🍅💡\0\u{feff}ø",
        image: &[255, 8, 0],
        units: i64::MIN,
        amount: -0.0,
        enabled,
        message,
    };
    let rows = [
        make(Presence::Missing, None),
        make(Presence::Null, Some(String::new())),
        make(Presence::Value(false), Some("0".into())),
    ];
    let buf = General::encode(&rows).unwrap();
    let result = General::decode::<Reading>(&buf).unwrap();
    assert_eq!(rows, result.as_slice());
    assert!(buf.as_ptr_range().contains(&result[0].name.as_ptr()));
    assert!(buf.as_ptr_range().contains(&result[1].image.as_ptr()));
    assert!(result[2].amount.is_sign_negative());
}

#[test]
fn rejects_nonfinite_quantities_in_both_directions() {
    #[derive(Record)]
    #[record(id = 21, version = 1)]
    struct Quantity {
        #[field(id = 1)]
        n: f64,
        #[field(id = 2)]
        m: f32,
    }
    let mut finite = General::encode(&[Quantity { n: 1.0, m: 2.0 }]).unwrap();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(General::encode(&[Quantity { n: value, m: 0.0 }]).is_err());
        assert!(General::encode(&[Quantity {
            n: 0.0,
            m: value as f32
        }])
        .is_err());
        finite[48..56].copy_from_slice(&value.to_le_bytes());
        assert!(General::decode::<Quantity>(&finite).is_err());
        finite[48..56].copy_from_slice(&0.0f64.to_le_bytes());
        finite[56..60].copy_from_slice(&(value as f32).to_le_bytes());
        assert!(General::decode::<Quantity>(&finite).is_err());
        finite[56..60].copy_from_slice(&0.0f32.to_le_bytes());
    }
}
