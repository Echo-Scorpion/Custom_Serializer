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
fn a_compact_reader_checks_the_whole_expected_layout_without_building_rows() {
    let t = schema();
    let compact = t.compact();
    let limits = Limits {
        max_row_storage: 0,
        ..Limits::portable()
    };
    let frame = Compact::encode(&source()).unwrap();
    let general = General::encode(&source()).unwrap();
    assert_eq!(compact.validate_frame(&frame, limits).unwrap(), 3);
    assert_eq!(
        compact
            .validate_frame(&Compact::encode::<Change>(&[]).unwrap(), limits)
            .unwrap(),
        0
    );
    assert!(t.validate_frame(&frame, limits).is_err());
    assert!(compact.validate_frame(&general, limits).is_err());
    assert_eq!(t.validate_frame(&general, limits).unwrap(), 3);
    for i in 0..frame.len() {
        assert!(compact.validate_frame(&frame[..i], limits).is_err());
    }
    for bit in 0..8 * frame.len() {
        let mut bad = frame.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        let expected = Compact::decode::<Change>(&bad).is_ok();
        assert_eq!(
            compact.validate_frame(&bad, limits).is_ok(),
            expected,
            "bit {bit}"
        );
    }
}

#[test]
fn compact_offsets_reuse_buffers_and_retain_or_borrow_exact_bytes() {
    let t = schema();
    let compact = t.compact();
    let mut limits = Limits {
        max_row_storage: 12,
        ..Limits::portable()
    };
    let frame = Compact::encode(&source()).unwrap();
    let mut offsets = Vec::with_capacity(9);
    let address = offsets.as_ptr();
    let mut page = Vec::new();
    let view = compact
        .index_frame_into(&frame, &mut offsets, &limits)
        .unwrap();
    view.select(&[2, 0, 2])
        .unwrap()
        .write_into(&mut page)
        .unwrap();
    let [a, _, c] = source();
    let [_, _, d] = source();
    let expected = Compact::encode(&[c, a, d]).unwrap();
    assert_eq!(page, expected);
    assert_eq!(offsets.as_ptr(), address);
    assert_eq!(offsets.len(), 3);
    assert_eq!(offsets[2] as usize, frame.len() - 24 - 4 * 12);
    let prepared = compact.prepare_frame(&frame, limits).unwrap();
    assert_eq!(prepared.as_bytes(), frame);
    let mut owned = Vec::with_capacity(frame.len() + 128);
    owned.extend_from_slice(&frame);
    let original = owned.as_ptr();
    let kept = compact.prepare_owned_frame(owned, limits).unwrap();
    assert_eq!(kept.as_bytes().as_ptr(), original);
    assert_eq!(kept.as_bytes(), frame);
    let mut bad = frame.clone();
    *bad.last_mut().unwrap() = 3;
    assert!(compact
        .index_frame_into(&bad, &mut offsets, &limits)
        .is_err());
    assert!(offsets.is_empty());
    assert!(compact.prepare_frame(&bad, limits).is_err());
    assert!(compact.prepare_owned_frame(bad, limits).is_err());
    assert_eq!(
        compact
            .index_frame_into(&frame, &mut offsets, &limits)
            .unwrap()
            .len(),
        3
    );
    limits.max_row_storage = 11;
    assert!(matches!(
        compact.index_frame_into(&frame, &mut offsets, &limits),
        Err(Error::Limit("row storage"))
    ));
    assert!(offsets.is_empty());
    assert!(matches!(
        compact.prepare_frame(&frame, limits),
        Err(Error::Limit("row storage"))
    ));
    limits.max_frame_bytes = frame.len() - 1;
    assert_eq!(
        compact.validate_frame(&frame, limits),
        Err(Error::Limit("frame bytes"))
    );
}

#[test]
fn compact_visits_borrow_text_and_stop_on_caller_or_wire_error() {
    let t = schema();
    let compact = t.compact();
    let frame = Compact::encode(&source()).unwrap();
    let range = frame.as_ptr_range();
    let mut got = Vec::new();
    let mut limits = Limits {
        max_row_storage: 4 * std::mem::size_of::<Value>(),
        ..Limits::portable()
    };
    compact
        .try_decode::<Error>(&frame, limits, |values| {
            assert_eq!(values.len(), 4);
            if let Value::Text(s) = values[0] {
                if !s.is_empty() {
                    assert!(range.contains(&s.as_ptr()));
                }
            } else {
                panic!("text expected")
            }
            if let Value::Bytes(bytes) = values[3] {
                assert!(range.contains(&bytes.as_ptr()));
            }
            got.push(values.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(
        got[0],
        [
            Value::Text(""),
            Value::I64(i64::MIN),
            Value::F64(-0.0),
            Value::Null
        ]
    );
    assert_eq!(
        got[1],
        [
            Value::Text("東京"),
            Value::I64(0),
            Value::Null,
            Value::Bytes(&[0, 255])
        ]
    );
    assert_eq!(
        got[2],
        [
            Value::Text(" 📦 "),
            Value::I64(i64::MAX),
            Value::F64(1.25),
            Value::Missing
        ]
    );
    let mut visits = 0;
    assert_eq!(
        compact.try_decode::<Error>(&frame, limits, |_| {
            visits += 1;
            Err(Error::Invalid("stopped"))
        }),
        Err(Error::Invalid("stopped"))
    );
    assert_eq!(visits, 1);
    let mut invalid = frame.clone();
    *invalid.last_mut().unwrap() = 3;
    let mut got = 0;
    assert!(compact
        .try_decode::<Error>(&invalid, limits, |_| {
            got += 1;
            Ok(())
        })
        .is_err());
    assert_eq!(got, 2);
    limits.max_row_storage -= 1;
    assert_eq!(
        compact.try_decode::<Error>(&frame, limits, |_| panic!("over budget")),
        Err(Error::Limit("row storage"))
    );
}

fn visit(
    i: usize,
    cells: &mut custom_serializer::CompactCells<'_, '_>,
) -> custom_serializer::Result<()> {
    let rows = source();
    let row = &rows[i];
    cells.push(Value::Text(row.code))?;
    cells.push(Value::I64(row.shift))?;
    cells.push(row.cost.map_or(Value::Null, Value::F64))?;
    cells.push(match row.destination {
        Presence::Missing => Value::Missing,
        Presence::Null => Value::Null,
        Presence::Value(bytes) => Value::Bytes(bytes),
    })
}

#[test]
fn compact_writes_use_the_checked_borrowed_schema_and_recover_after_failures() {
    let t = schema();
    let compact = t.compact();
    let limits = Limits::portable();
    let expected = Compact::encode(&source()).unwrap();
    let mut out = Vec::with_capacity(1024);
    let storage = out.as_ptr();
    compact.try_encode_into(3, &mut out, limits, visit).unwrap();
    assert_eq!(out, expected);
    assert_eq!(out.as_ptr(), storage);
    assert_eq!(
        compact.try_prepare(3, limits, visit).unwrap().as_bytes(),
        expected
    );
    let failed = compact.try_encode_into(3, &mut out, limits, |i, cells| {
        if i == 1 {
            return Err(Error::Invalid("projection"));
        }
        visit(i, cells)
    });
    assert_eq!(failed, Err(Error::Invalid("projection")));
    assert!(out.is_empty());
    compact.try_encode_into(0, &mut out, limits, visit).unwrap();
    assert_eq!(out, Compact::encode::<Change>(&[]).unwrap());
    assert_eq!(
        compact.try_encode_into(1, &mut out, limits, |_, cells| cells
            .push(Value::Text("short"))),
        Err(Error::SchemaMismatch)
    );
    assert!(out.is_empty());
    compact.try_encode_into(3, &mut out, limits, visit).unwrap();
    assert_eq!(out, expected);
}

#[cfg(feature = "delta")]
#[test]
fn compact_writes_the_snapshot_header_without_building_a_frame_first() {
    use custom_serializer::{Checkpoint, Layout, Snapshot};
    let t = schema();
    let limits = Limits::portable();
    let page = Checkpoint {
        stream: u64::MAX,
        revision: 42,
        count: 3,
    };
    let mut out = Vec::new();
    t.compact()
        .try_encode_snapshot_into(page, &mut out, limits, visit)
        .unwrap();
    let expected = Snapshot::new(u64::MAX, 42, Vec::from(source()))
        .encode(Layout::Compact)
        .unwrap();
    assert_eq!(out, expected);
    let low = Limits {
        max_frame_bytes: out.len() - 1,
        ..limits
    };
    assert_eq!(
        t.compact()
            .try_encode_snapshot_into(page, &mut out, low, visit),
        Err(Error::Limit("frame bytes"))
    );
    assert!(out.is_empty());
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
