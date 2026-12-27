#![cfg(all(feature = "derive", feature = "columnar"))]
use custom_serializer::{Columnar, Record, Value};

#[derive(Record, Debug, PartialEq)]
#[record(id = 43, version = 1)]
struct Sale<'a> {
    #[field(id = 1)]
    label: &'a str,
    #[field(id = 3)]
    sold: i32,
    #[field(id = 4)]
    cancelled: Option<bool>,
}

#[test]
fn scans_columns_without_materializing_other_fields() {
    let rows = [
        Sale {
            label: "Part A",
            sold: 14,
            cancelled: Some(false),
        },
        Sale {
            label: "Φ",
            sold: -2,
            cancelled: None,
        },
    ];
    let buf = Columnar::encode(&rows).unwrap();
    assert_eq!(Columnar::decode::<Sale>(&buf).unwrap(), rows);
    let view = Columnar::view::<Sale>(&buf).unwrap();
    let sold = view.column(3).unwrap();
    assert_eq!(view.len(), 2);
    assert_eq!(sold.bytes(), &[14, 0, 0, 0, 254, 255, 255, 255]);
    assert_eq!(
        sold.values().collect::<Vec<_>>(),
        [Value::I32(14), Value::I32(-2)]
    );
    assert!(buf.as_ptr_range().contains(&sold.bytes().as_ptr()));
    assert!(view.column(2).is_none());
    let mut bad = buf.clone();
    *bad.last_mut().unwrap() = 7;
    assert!(Columnar::view::<Sale>(&bad).is_err());
    bad = buf;
    bad[64..68].fill(255);
    assert!(Columnar::decode::<Sale>(&bad).is_err());
    let empty = Columnar::encode::<Sale>(&[]).unwrap();
    assert!(Columnar::view::<Sale>(&empty).unwrap().is_empty());
}
