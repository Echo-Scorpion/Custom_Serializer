#![cfg(all(feature = "bindings", feature = "compact", feature = "derive"))]

use custom_serializer::{Compact, Error, General, Limits, Presence, Record, Template, Value};

#[derive(Record, Debug, PartialEq)]
#[record(id = 41, version = 2)]
struct Change<'a> {
    #[field(id = 1, max_len = 40)]
    code: &'a str,
    #[field(id = 2)]
    shift: i64,
    #[field(id = 3)]
    cost: Option<f64>,
    #[field(id = 4, max_len = 16)]
    destination: Presence<&'a [u8]>,
}

fn source() -> [Change<'static>; 3] {
    [
        Change {
            code: "",
            shift: i64::MIN,
            cost: Some(-0.0),
            destination: Presence::Null,
        },
        Change {
            code: "東京",
            shift: 0,
            cost: None,
            destination: Presence::Value(&[0, 255]),
        },
        Change {
            code: " 📦 ",
            shift: i64::MAX,
            cost: Some(1.25),
            destination: Presence::Missing,
        },
    ]
}

fn schema() -> Template {
    Template::from_bytes(&General::encode::<Change>(&[]).unwrap()).unwrap()
}

fn capture(
    rows: &[Change<'_>],
    limits: Limits,
) -> custom_serializer::Result<custom_serializer::PreparedBatch> {
    schema().try_prepare_compact(rows.len(), limits, |i, cells| {
        let row = &rows[i];
        cells.push(Value::Text(row.code))?;
        cells.push(Value::I64(row.shift))?;
        cells.push(row.cost.map_or(Value::Null, Value::F64))?;
        cells.push(match row.destination {
            Presence::Missing => Value::Missing,
            Presence::Null => Value::Null,
            Presence::Value(bytes) => Value::Bytes(bytes),
        })
    })
}

#[test]
fn compact_capture_matches_typed_output_and_preserves_checked_order() {
    let expected = Compact::encode(&source()).unwrap();
    let mut limits = Limits {
        max_frame_bytes: expected.len(),
        max_row_storage: 12,
        ..Limits::portable()
    };
    let batch = capture(&source(), limits).unwrap();
    assert_eq!(batch.as_bytes(), expected);
    let mut selected = vec![];
    batch.copy_selected_into(&[1, 0, 1], &mut selected).unwrap();
    let [a, b, _] = source();
    let [_, c, _] = source();
    assert_eq!(selected, Compact::encode(&[b, a, c]).unwrap());
    let page = Compact::decode::<Change>(&selected).unwrap();
    assert!(page[1].cost.unwrap().is_sign_negative());
    limits.max_frame_bytes -= 1;
    assert!(matches!(
        capture(&source(), limits),
        Err(Error::Limit("frame bytes"))
    ));
    limits.max_frame_bytes += 1;
    limits.max_row_storage -= 1;
    assert!(matches!(
        capture(&source(), limits),
        Err(Error::Limit("row storage"))
    ));
    assert_eq!(
        capture(&[], limits).unwrap().as_bytes(),
        Compact::encode::<Change>(&[]).unwrap()
    );
}

#[test]
fn failed_compact_visits_do_not_install_a_partial_record() {
    let template = schema();
    let limits = Limits::portable();
    let mut visits = Vec::new();
    let failed = template.try_prepare_compact(3, limits, |i, cells| {
        visits.push(i);
        cells.push(Value::Text("bin"))?;
        if i == 1 {
            return Err(Error::Invalid("projection"));
        }
        cells.push(Value::I64(0))?;
        cells.push(Value::Null)?;
        cells.push(Value::Missing)
    });
    assert!(matches!(failed, Err(Error::Invalid("projection"))));
    assert_eq!(visits, [0, 1]);
    let short = template.try_prepare_compact(1, limits, |_, cells| cells.push(Value::Text("bin")));
    assert!(matches!(short, Err(Error::SchemaMismatch)));
    let ignored = template.try_prepare_compact(1, limits, |_, cells| {
        cells.push(Value::Text("code"))?;
        cells.push(Value::I64(0))?;
        cells.push(Value::Null)?;
        cells.push(Value::Missing)?;
        assert!(cells.push(Value::Bool(true)).is_err());
        Ok::<_, Error>(())
    });
    assert!(matches!(ignored, Err(Error::SchemaMismatch)));
    let limited = template.try_prepare_compact(
        1,
        Limits {
            max_value_bytes: 3,
            ..limits
        },
        |_, cells| {
            let _ = cells.push(Value::Text("📦"));
            Ok::<_, Error>(())
        },
    );
    assert!(matches!(limited, Err(Error::Limit("value bytes"))));
    let oversized = template.try_prepare_compact(
        usize::MAX,
        limits,
        |_, _| -> custom_serializer::Result<()> { panic!("count checked before conversion") },
    );
    assert!(matches!(oversized, Err(Error::Limit("row count"))));
    assert!(capture(&source(), limits).is_ok());
}

#[cfg(feature = "delta")]
#[test]
fn compact_snapshots_remain_independent_of_general_delta_payloads() {
    use custom_serializer::{Checkpoint, Layout, Snapshot};
    let b = capture(&source(), Limits::portable()).unwrap();
    let mut out = Vec::new();
    b.copy_snapshot_into(9, 7, &[2, 0], &mut out).unwrap();
    let [a, _, c] = source();
    let source = Snapshot::new(9, 7, vec![c, a]);
    assert_eq!(out, source.encode(Layout::Compact).unwrap());
    let base = Checkpoint {
        stream: 9,
        revision: 7,
        count: 2,
    };
    assert!(matches!(
        b.select_range(0..1).unwrap().delta(base, 8, &[0]),
        Err(Error::LayoutMismatch)
    ));
}
