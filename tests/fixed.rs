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
