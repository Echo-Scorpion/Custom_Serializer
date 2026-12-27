//! A consumer using the same Rust record for JSON and binary pages.
use custom_serializer::{BoundedText, General, Presence, Record};
use serde::{Deserialize, Serialize};

#[derive(Record, Serialize, Deserialize, PartialEq, Debug)]
#[record(id = 711, version = 1)]
struct Part {
    #[field(id = 1)]
    code: BoundedText<6>,
    #[field(id = 2)]
    #[serde(default, skip_serializing_if = "Presence::is_missing")]
    quantity: Presence<i32>,
}

#[test]
fn the_same_record_preserves_missing_null_and_zero_on_either_route() {
    let json = r#"[{"code":"001"},{"code":"ééé","quantity":null},{"code":"0","quantity":0}]"#;
    let parts: Vec<Part> = serde_json::from_str(json).unwrap();
    assert_eq!(parts[0].code.as_str(), "001");
    assert_eq!(parts[1].code.as_str(), "ééé");
    assert_eq!(parts[0].quantity, Presence::Missing);
    assert_eq!(parts[1].quantity, Presence::Null);
    assert_eq!(parts[2].quantity, Presence::Value(0));
    let frame = General::encode(&parts).unwrap();
    let back = General::decode::<Part>(&frame).unwrap();
    assert_eq!(serde_json::to_string(&back).unwrap(), json);
    assert!(serde_json::from_str::<Part>(r#"{"code":"éééé"}"#).is_err());
    assert!(serde_json::to_string(&Presence::<i64>::Missing).is_err());
}
