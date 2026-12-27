#![cfg(feature = "derive")]

use custom_serializer::Record;

#[derive(Record)]
#[record(id = 301, version = 3)]
struct Mapping {
    #[field(id = 12)]
    r#type: i32,
    #[field(id = 2, client_name = "partNumber", max_len = 24)]
    sku: String,
    #[field(id = 7)]
    available: Option<bool>,
    #[field(id = 8)]
    note: custom_serializer::Presence<Vec<u8>>,
    #[field(id = 10)]
    revision: u64,
}

#[test]
fn exported_names_follow_wire_ids_and_survive_rust_renames() {
    assert_eq!(
        Mapping::FIELD_NAMES,
        ["partNumber", "available", "note", "revision", "type"]
    );
    assert_eq!(Mapping::SCHEMA.fields[0].id, 2);
}

#[cfg(feature = "bindings")]
#[test]
fn generated_modules_expose_named_types_for_the_same_portable_template() {
    use custom_serializer::{Bindings, General, Limits};
    let files = Bindings::for_record::<Mapping>().unwrap();
    assert_eq!(files.template, General::encode::<Mapping>(&[]).unwrap());
    assert_eq!(Limits::portable().max_rows, 100_000);
    assert_eq!(Limits::portable().max_cells, 1_000_000);
    assert!(files.python.contains("\"note\": NotRequired[bytes | None]"));
    assert!(files.python.contains("\"available\": bool | None"));
    assert!(files.typescript.contains("\"note\"?: Uint8Array | null"));
    assert!(files.typescript.contains("\"revision\": bigint"));
    assert!(!files.typescript.contains("sku"));
    assert_eq!(files, Bindings::for_record::<Mapping>().unwrap());
}

#[cfg(feature = "bindings")]
#[test]
fn a_name_mapping_cannot_shadow_another_field_or_change_the_object_prototype() {
    use custom_serializer::Bindings;
    #[derive(Record)]
    #[record(id = 1, version = 1)]
    struct Duplicate {
        #[field(id = 1)]
        id: u8,
        #[field(id = 2, client_name = "id")]
        alias: u16,
    }
    #[derive(Record)]
    #[record(id = 2, version = 1)]
    struct UnsafeKey {
        #[field(id = 1, client_name = "__proto__")]
        title: String,
    }
    #[derive(Record)]
    #[record(id = 3, version = 1)]
    struct LineBreak {
        #[field(id = 1, client_name = "key\nnext")]
        count: u32,
    }
    assert!(Bindings::for_record::<Duplicate>().is_err());
    assert!(Bindings::for_record::<UnsafeKey>().is_err());
    assert!(Bindings::for_record::<LineBreak>().is_err());
}
