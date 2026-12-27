#![cfg(feature = "derive")]
use custom_serializer::{General, Record};

#[derive(Debug, PartialEq, Record)]
#[record(id = 1088, version = 2)]
struct Report {
    #[field(id = 4)]
    count: u16,
    #[field(id = 1)]
    key: u32,
}
impl Report {
    const SCHEMA: &'static str = "report";
}

#[test]
fn generated_access_uses_the_record_schema_even_if_the_type_has_an_inherent_constant() {
    assert_eq!(Report::SCHEMA, "report");
    let rows = [Report {
        count: 0x5678,
        key: 0x04030201,
    }];
    let frame = General::encode(&rows).unwrap();
    assert_eq!(&frame[48..], &[1, 2, 3, 4, 0x78, 0x56]);
    assert_eq!(General::decode::<Report>(&frame).unwrap(), rows);
}
