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
    assert!(files
        .typescript
        .contains("row[\"partNumber\"] = next.text()"));
    assert!(files
        .typescript
        .contains("row[\"available\"] = next.bool() as boolean | null;"));
    assert!(files
        .typescript
        .contains("if (value !== undefined) row[\"note\"]"));
    assert!(files
        .typescript
        .contains("row[\"revision\"] = next() as bigint;"));
    assert!(files
        .typescript
        .contains("row[\"type\"] = next.i32() as number;"));
    assert!(!files.typescript.contains("sku"));
    assert_eq!(files, Bindings::for_record::<Mapping>().unwrap());
}

#[cfg(feature = "bindings")]
#[test]
fn named_typescript_rows_with_every_property_use_a_single_literal_in_id_order() {
    #[derive(Record)]
    #[record(id = 302, version = 1)]
    struct Line {
        #[field(id = 3)]
        posted: bool,
        #[field(id = 1, client_name = "part.no", max_len = 48)]
        code: String,
        #[field(id = 2)]
        cost: Option<f64>,
    }

    let files = custom_serializer::Bindings::for_record::<Line>().unwrap();
    let constructor = files.typescript.split_once("(next) => {").unwrap().1;
    assert_eq!(
        constructor.trim(),
        r#"return {
    "part.no": next.text() as string,
    "cost": next.f64() as number | null,
    "posted": next.bool() as boolean,
  };
});"#
    );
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
    #[derive(Record)]
    #[record(id = 4, version = 1)]
    struct Inherited {
        #[field(id = 1, client_name = "toString")]
        display: custom_serializer::Presence<String>,
    }
    assert!(Bindings::for_record::<Duplicate>().is_err());
    assert!(Bindings::for_record::<UnsafeKey>().is_err());
    assert!(Bindings::for_record::<LineBreak>().is_err());
    assert!(Bindings::for_record::<Inherited>().is_err());
}

#[cfg(feature = "bindings")]
#[test]
fn a_runtime_template_produces_the_same_general_bytes_as_a_derived_record() {
    use custom_serializer::{General, Limits, Presence, Template, Value};
    let template = Template::from_bytes(&General::encode::<Mapping>(&[]).unwrap()).unwrap();
    assert_eq!(template.fields(), Mapping::SCHEMA.fields);
    let expected = Mapping {
        sku: "AB-3".into(),
        available: None,
        note: Presence::Missing,
        revision: u64::MAX,
        r#type: -300,
    };
    let mut out = vec![1, 2];
    template
        .try_encode_into(1, &mut out, Limits::portable(), |i, cells| {
            assert_eq!(i, 0);
            cells.push(Value::Text("AB-3"))?;
            cells.push(Value::Null)?;
            cells.push(Value::Missing)?;
            cells.push(Value::U64(u64::MAX))?;
            cells.push(Value::I32(-300))
        })
        .unwrap();
    assert_eq!(out, General::encode(&[expected]).unwrap());
}

#[cfg(feature = "bindings")]
#[test]
fn a_partial_dynamic_row_or_an_ignored_error_never_leaves_sendable_bytes() {
    use custom_serializer::{Error, General, Limits, Template, Value};
    let bytes = General::encode::<Mapping>(&[]).unwrap();
    for end in 0..bytes.len() {
        assert!(Template::from_bytes(&bytes[..end]).is_err());
    }
    for (offset, value) in [
        (4, 3),
        (5, 2),
        (6, 0),
        (8, 0),
        (12, 0),
        (16, 1),
        (20, 1),
        (26, 0),
        (27, 3),
        (36, 2),
        (40, 4),
    ] {
        let mut invalid = bytes.clone();
        if offset == 8 {
            invalid[8..12].fill(0)
        }
        invalid[offset] = value;
        assert!(Template::from_bytes(&invalid).is_err(), "byte {offset}");
    }
    let template = Template::from_bytes(&bytes).unwrap();
    let mut out = vec![99];
    let options = [
        Value::Text("A"),
        Value::Null,
        Value::Missing,
        Value::U64(0),
        Value::I32(7),
        Value::U8(1),
    ];
    for n in [0, 1, 4, 6] {
        out.push(90);
        let result: Result<(), Error> =
            template.try_encode_into(1, &mut out, Limits::portable(), |_, cells| {
                for value in &options[..n] {
                    let _ = cells.push(*value);
                }
                Ok(())
            });
        assert!(result.is_err(), "{n} values");
        assert!(out.is_empty());
    }
    let result: Result<(), Error> =
        template.try_encode_into(1, &mut out, Limits::portable(), |_, cells| {
            let _ = cells.push(Value::Text("an overly long description that should fail"));
            for v in &options[..5] {
                let _ = cells.push(*v);
            }
            Ok(())
        });
    assert!(matches!(result, Err(Error::Limit(_))));
    assert!(out.is_empty());
}

#[cfg(feature = "bindings")]
#[test]
fn impossible_dynamic_counts_fail_before_visiting_even_a_valid_prefix() {
    use custom_serializer::{Error, General, Limits, Presence, Template};
    let template = Template::from_bytes(&General::encode::<Mapping>(&[]).unwrap()).unwrap();
    let mut frame = General::encode(&[Mapping {
        sku: String::new(),
        available: None,
        note: Presence::Missing,
        revision: 0,
        r#type: 0,
    }])
    .unwrap();
    frame[16..20].copy_from_slice(&2_u32.to_le_bytes());
    let mut visits = 0;
    let result: Result<(), Error> = template.try_decode(&frame, Limits::portable(), |_| {
        visits += 1;
        Ok(())
    });
    assert_eq!(result, Err(Error::Truncated));
    assert_eq!(visits, 0);
}

#[cfg(feature = "bindings")]
#[test]
fn dynamic_reads_require_the_whole_trusted_general_schema_and_strict_values() {
    use custom_serializer::{General, Limits, Presence, Template, Value};
    let schema = General::encode::<Mapping>(&[]).unwrap();
    let template = Template::from_bytes(&schema).unwrap();
    let row = Mapping {
        sku: "ä".into(),
        available: Some(false),
        note: Presence::Value(vec![2]),
        revision: 100,
        r#type: -31,
    };
    let frame = General::encode(&[row]).unwrap();
    let mut seen = Vec::new();
    template
        .try_decode(
            &frame,
            Limits::portable(),
            |cells| -> custom_serializer::Result<()> {
                seen.extend_from_slice(cells);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(
        seen,
        [
            Value::Text("ä"),
            Value::Bool(false),
            Value::Bytes(&[2]),
            Value::U64(100),
            Value::I32(-31)
        ]
    );
    let valid = |b: &[u8], limits| -> custom_serializer::Result<()> {
        template.try_decode(b, limits, |_| Ok(()))
    };
    for i in 0..frame.len() {
        assert!(valid(&frame[..i], Limits::portable()).is_err());
        for bit in 0..8 {
            let mut mutated = frame.clone();
            mutated[i] ^= 1 << bit;
            assert_eq!(
                valid(&mutated, Limits::portable()).is_ok(),
                General::decode::<Mapping>(&mutated).is_ok()
            );
        }
    }
    assert!(valid(
        &frame,
        Limits {
            max_value_bytes: 1,
            ..Limits::portable()
        }
    )
    .is_err());
    assert!(valid(
        &frame,
        Limits {
            max_rows: 0,
            ..Limits::portable()
        }
    )
    .is_err());
    assert!(valid(
        &frame,
        Limits {
            max_frame_bytes: frame.len() - 1,
            ..Limits::portable()
        }
    )
    .is_err());
}

#[cfg(all(feature = "bindings", feature = "delta"))]
#[test]
fn one_pass_dynamic_snapshots_and_replacements_match_typed_messages() {
    use custom_serializer::{
        Cells, Checkpoint, Delta, General, Layout, Limits, Presence, Snapshot, Template, Value,
    };
    let template = Template::from_bytes(&General::encode::<Mapping>(&[]).unwrap()).unwrap();
    let make = || Mapping {
        sku: "K".into(),
        available: Some(false),
        note: Presence::Null,
        revision: 4,
        r#type: 7,
    };
    let write = |_: usize, cells: &mut Cells<'_, '_>| {
        cells.push(Value::Text("K"))?;
        cells.push(Value::Bool(false))?;
        cells.push(Value::Null)?;
        cells.push(Value::U64(4))?;
        cells.push(Value::I32(7))
    };
    let limit = Limits::portable();
    let mut bytes = vec![42];
    let full = Snapshot::new(99, 11, vec![make(), make()]);
    template
        .try_encode_snapshot_into(full.checkpoint(), &mut bytes, limit, write)
        .unwrap();
    assert_eq!(bytes, full.encode(Layout::General).unwrap());
    let expected = Delta::encode_changes(full.checkpoint(), 12, &[(1, make())]).unwrap();
    template
        .try_encode_changes_into(full.checkpoint(), 12, 1, &mut bytes, limit, |i, c| {
            write(i, c).map(|_| 1)
        })
        .unwrap();
    assert_eq!(bytes, expected);
    for (revision, positions) in [
        (11, &[0][..]),
        (12, &[2]),
        (12, &[1, 1]),
        (13, &[1, 0]),
        (12, &[0, 1, 2]),
    ] {
        bytes.push(0);
        assert!(template
            .try_encode_changes_into(
                full.checkpoint(),
                revision,
                positions.len(),
                &mut bytes,
                limit,
                |i, c| write(i, c).map(|_| positions[i])
            )
            .is_err());
        assert!(bytes.is_empty());
    }
    let too_short = Limits {
        max_frame_bytes: expected.len() - 1,
        ..limit
    };
    assert!(template
        .try_encode_changes_into(full.checkpoint(), 12, 1, &mut bytes, too_short, |i, c| {
            write(i, c).map(|_| 1)
        })
        .is_err());
    assert!(bytes.is_empty());
    let many = Checkpoint {
        count: 100_001,
        ..full.checkpoint()
    };
    assert!(template
        .try_encode_changes_into(many, 12, 0, &mut bytes, limit, |i, c| write(i, c)
            .map(|_| 1))
        .is_err());
    assert!(bytes.is_empty());
}
