#![cfg(feature = "derive")]

use custom_serializer::{General, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 17, version = 1)]
struct Part {
    #[field(id = 2)]
    count: u32,
    #[field(id = 1)]
    code: String,
}

#[test]
fn general_preserves_field_identity_and_unicode() {
    let rows = [Part {
        code: "0003-Ø".into(),
        count: 12,
    }];
    let bytes = General::encode(&rows).unwrap();
    assert_eq!(General::decode::<Part>(&bytes).unwrap(), rows);
    assert_eq!(
        bytes,
        [
            67, 83, 70, 49, 1, 0, 2, 0, 17, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 15, 0, 0, 0, 1, 0, 12,
            0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 48, 48, 48,
            51, 45, 195, 152, 12, 0, 0, 0
        ]
    );
}

#[test]
fn limits_reject_oversized_inputs_before_allocation_and_reuse_is_clean() {
    use custom_serializer::{Error, Limits};
    let rows = [Part {
        code: "123456".into(),
        count: 5,
    }];
    let mut buf = Vec::with_capacity(1024);
    let ptr = buf.as_ptr();
    General::encode_into(&rows, &mut buf).unwrap();
    assert_eq!(buf.as_ptr(), ptr);
    let limits = Limits {
        max_value_bytes: 5,
        ..Limits::default()
    };
    assert_eq!(
        General::decode_with_limits::<Part>(&buf, limits),
        Err(Error::Limit("value bytes"))
    );
    assert_eq!(
        General::encode_into_with_limits(&rows, &mut buf, limits),
        Err(Error::Limit("value bytes"))
    );
    assert!(buf.is_empty());
    General::encode_into(&rows, &mut buf).unwrap();
    buf[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        General::decode::<Part>(&buf),
        Err(Error::Limit("row count"))
    );
}
