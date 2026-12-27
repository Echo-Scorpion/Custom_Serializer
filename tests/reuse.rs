#![cfg(feature = "derive")]
use custom_serializer::{Error, General, Limits, Presence, Record};

#[derive(Debug, PartialEq, Record)]
#[record(id = 702, version = 1)]
struct Part {
    #[field(id = 1, max_len = 64)]
    code: String,
    #[field(id = 2, max_len = 64)]
    notes: Presence<Vec<u8>>,
    #[field(id = 3)]
    count: Option<u32>,
    #[field(id = 4)]
    valid: bool,
}

fn part(i: u32) -> Part {
    Part {
        code: format!("item-{i}"),
        notes: Presence::Value(vec![i as u8, 99]),
        count: Some(i),
        valid: i % 2 == 0,
    }
}

#[test]
fn decode_into_reuses_owned_fields_and_clears_any_partial_batch_on_error() {
    let mut dest = vec![part(999), part(200), part(30)];
    let ptr = dest.as_ptr();
    let text = dest[0].code.as_ptr();
    let bytes = match &dest[0].notes {
        Presence::Value(v) => v.as_ptr(),
        _ => unreachable!(),
    };
    let input = vec![
        part(1),
        Part {
            code: String::new(),
            notes: Presence::Missing,
            count: None,
            valid: true,
        },
    ];
    let frame = General::encode(&input).unwrap();
    General::decode_into(&frame, &mut dest).unwrap();
    assert_eq!(dest, input);
    assert_eq!(ptr, dest.as_ptr());
    assert_eq!(text, dest[0].code.as_ptr());
    assert!(matches!(&dest[0].notes,Presence::Value(v) if bytes == v.as_ptr()));
    let mut bad = frame.clone();
    *bad.last_mut().unwrap() = 3;
    assert_eq!(
        General::decode_into(&bad, &mut dest),
        Err(Error::Invalid("boolean"))
    );
    assert!(dest.is_empty());
    General::decode_into(&frame, &mut dest).unwrap();
    assert_eq!(dest, input);
    let limits = Limits {
        max_rows: 1,
        ..Limits::default()
    };
    assert!(General::decode_into_with_limits(&frame, &mut dest, limits).is_err());
    assert!(dest.is_empty());
}
