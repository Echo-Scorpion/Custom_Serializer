#![cfg(all(feature = "derive", feature = "fixed"))]
use custom_serializer::{Error, Fixed, General, Presence, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 19, version = 1)]
struct Ledger<'a> {
    #[field(id = 1, max_len = 6)]
    code: &'a str,
    #[field(id = 2, max_len = 16, tag = 32)]
    amount: Presence<&'a str>,
    #[field(id = 3)]
    checked: Option<bool>,
}

#[test]
fn fixed_slots_are_padded_checked_and_never_truncated() {
    let input = [
        Ledger {
            code: "ééé",
            amount: Presence::Value("-010.4500"),
            checked: Some(false),
        },
        Ledger {
            code: "0001",
            amount: Presence::Null,
            checked: None,
        },
        Ledger {
            code: "",
            amount: Presence::Missing,
            checked: Some(true),
        },
    ];
    let bytes = Fixed::encode(&input).unwrap();
    assert_eq!(bytes.len(), 24 + 36 + 3 * (4 + 6 + 1 + 4 + 16 + 2));
    assert_eq!(Fixed::decode::<Ledger>(&bytes).unwrap(), input);
    assert_eq!(
        General::decode::<Ledger>(&bytes),
        Err(Error::LayoutMismatch)
    );
    let mut noncanonical = bytes.clone();
    noncanonical[60 + 33 + 4 + 4] = 1;
    assert!(Fixed::decode::<Ledger>(&noncanonical).is_err());
    let wide = Ledger {
        code: "aééé",
        amount: Presence::Missing,
        checked: None,
    };
    assert!(Fixed::encode(&[wide]).is_err());
}

#[test]
fn indexed_rows_check_the_frame_shape_and_only_decode_requested_slots() {
    let rows = [
        Ledger {
            code: "abc",
            amount: Presence::Value("10"),
            checked: Some(true),
        },
        Ledger {
            code: "xyz",
            amount: Presence::Missing,
            checked: None,
        },
    ];
    let mut frame = Fixed::encode(&rows).unwrap();
    let index = Fixed::index::<Ledger>(&frame).unwrap();
    assert_eq!(index.len(), 2);
    assert!(!index.is_empty());
    assert_eq!(
        index.get(1).unwrap(),
        Some(Ledger {
            code: "xyz",
            amount: Presence::Missing,
            checked: None
        })
    );
    assert_eq!(index.get(usize::MAX).unwrap(), None);
    assert_eq!(
        index
            .iter()
            .collect::<custom_serializer::Result<Vec<_>>>()
            .unwrap(),
        rows
    );
    let empty = Fixed::encode::<Ledger>(&[]).unwrap();
    assert!(Fixed::index::<Ledger>(&empty).unwrap().is_empty());
    let mut short = frame[..frame.len() - 1].to_vec();
    let payload = u32::try_from(short.len() - 60).unwrap();
    short[20..24].copy_from_slice(&payload.to_le_bytes());
    assert!(Fixed::index::<Ledger>(&short).is_err());
    // A bad boolean in the first slot cannot silently pass a full decode.
    frame[60 + 32] = 7;
    let index = Fixed::index::<Ledger>(&frame).unwrap();
    assert!(index.get(0).is_err());
    assert_eq!(index.get(1).unwrap().unwrap().code, "xyz");
    assert!(Fixed::decode::<Ledger>(&frame).is_err());
}

#[test]
fn fixed_width_is_available_to_const_consumers() {
    const WIDTH: usize = match Ledger::SCHEMA.fixed_width() {
        Ok(width) => width,
        Err(_) => panic!("invalid fixed schema"),
    };
    assert_eq!(WIDTH, 33);
}

#[test]
fn fixed_rows_check_each_padding_byte_across_block_boundaries() {
    #[derive(Record, Debug, PartialEq)]
    #[record(id = 129, version = 1)]
    struct Wide<'a> {
        #[field(id = 1, max_len = 131)]
        raw: &'a [u8],
    }
    let contents = [0x9a; 131];
    for used in 0..=contents.len() {
        let row = Wide {
            raw: &contents[..used],
        };
        let mut frame = Fixed::encode(std::slice::from_ref(&row)).unwrap();
        assert_eq!(Fixed::decode::<Wide>(&frame).unwrap(), [row]);
        for i in frame.len() - (contents.len() - used)..frame.len() {
            frame[i] = 1;
            assert!(
                Fixed::index::<Wide>(&frame).unwrap().get(0).is_err(),
                "accepted changed byte {i} at length {used}"
            );
            frame[i] = 0;
        }
    }
}
