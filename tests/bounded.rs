#![cfg(all(feature = "derive", feature = "fixed"))]
use custom_serializer::{BoundedText, Fixed, General, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 452, version = 1)]
struct Code {
    #[field(id = 1)]
    name: BoundedText<6>,
    #[field(id = 2)]
    alt: Option<BoundedText<8>>,
}
#[derive(Record, Debug, PartialEq)]
#[record(id = 452, version = 1)]
struct Borrowed<'a> {
    #[field(id = 1, max_len = 6)]
    name: &'a str,
    #[field(id = 2, max_len = 8)]
    alt: Option<&'a str>,
}

#[test]
fn inline_text_has_a_checked_width_and_a_portable_descriptor() {
    let input = [Code {
        name: BoundedText::new("💡ø").unwrap(),
        alt: Some("00".try_into().unwrap()),
    }];
    assert!(BoundedText::<6>::new("💡ø!").is_err());
    assert_eq!(input[0].name.as_str(), "💡ø");
    let borrowed = [Borrowed {
        name: "💡ø",
        alt: Some("00"),
    }];
    assert_eq!(Code::SCHEMA, Borrowed::SCHEMA);
    let frame = Fixed::encode(&input).unwrap();
    assert_eq!(frame, Fixed::encode(&borrowed).unwrap());
    assert_eq!(Fixed::decode::<Code>(&frame).unwrap(), input);
    assert_eq!(
        General::decode::<Code>(&General::encode(&borrowed).unwrap()).unwrap(),
        input
    );
}
