#![cfg(all(feature = "derive", feature = "columnar"))]

use custom_serializer::{ColumnData, ColumnInput, Columnar, Limits, Record};

#[derive(Record, Debug, PartialEq)]
#[record(id = 314, version = 1)]
struct Quantity {
    #[field(id = 4)]
    on_hand: u32,
    #[field(id = 16)]
    delta: i32,
}

#[test]
fn required_typed_columns_match_ordinary_frames_and_reuse_the_destination() {
    let source = [
        Quantity {
            on_hand: 0,
            delta: i32::MIN,
        },
        Quantity {
            on_hand: u32::MAX,
            delta: 14,
        },
    ];
    let columns = [
        ColumnInput::new(4, ColumnData::U32(&[0, u32::MAX])),
        ColumnInput::new(16, ColumnData::I32(&[i32::MIN, 14])),
    ];
    let expected = Columnar::encode(&source).unwrap();
    let mut out = vec![0xab; expected.len() + 11];
    let start = out.as_ptr();
    Columnar::encode_columns_into_with_limits::<Quantity>(2, &columns, &mut out, Limits::default())
        .unwrap();
    assert_eq!(out.as_ptr(), start);
    assert_eq!(out, expected);
    assert_eq!(Columnar::decode::<Quantity>(&out).unwrap(), source);
    let empty = [
        ColumnInput::new(4, ColumnData::U32(&[])),
        ColumnInput::new(16, ColumnData::I32(&[])),
    ];
    assert_eq!(
        Columnar::encode_columns::<Quantity>(0, &empty).unwrap(),
        Columnar::encode::<Quantity>(&[]).unwrap()
    );
}

#[derive(Record, Debug, PartialEq)]
#[record(id = 315, version = 1)]
struct Scalars {
    #[field(id = 1)]
    c1: u8,
    #[field(id = 2)]
    c2: u16,
    #[field(id = 3)]
    c3: u32,
    #[field(id = 4)]
    c4: u64,
    #[field(id = 5)]
    c5: i8,
    #[field(id = 6)]
    c6: i16,
    #[field(id = 7)]
    c7: i32,
    #[field(id = 8)]
    c8: i64,
    #[field(id = 9)]
    c9: f32,
    #[field(id = 10)]
    c10: f64,
    #[field(id = 11)]
    c11: bool,
}

#[test]
fn every_scalar_preserves_bits_and_all_failures_clear_output() {
    let rows = [Scalars {
        c1: u8::MAX,
        c2: 65530,
        c3: u32::MAX,
        c4: u64::MAX,
        c5: i8::MIN,
        c6: -32768,
        c7: i32::MIN,
        c8: i64::MIN,
        c9: -0.0,
        c10: f64::MIN_POSITIVE,
        c11: true,
    }];
    let columns = [
        ColumnInput::new(1, ColumnData::U8(&[u8::MAX])),
        ColumnInput::new(2, ColumnData::U16(&[65530])),
        ColumnInput::new(3, ColumnData::U32(&[u32::MAX])),
        ColumnInput::new(4, ColumnData::U64(&[u64::MAX])),
        ColumnInput::new(5, ColumnData::I8(&[i8::MIN])),
        ColumnInput::new(6, ColumnData::I16(&[-32768])),
        ColumnInput::new(7, ColumnData::I32(&[i32::MIN])),
        ColumnInput::new(8, ColumnData::I64(&[i64::MIN])),
        ColumnInput::new(9, ColumnData::F32(&[-0.0])),
        ColumnInput::new(10, ColumnData::F64(&[f64::MIN_POSITIVE])),
        ColumnInput::new(11, ColumnData::Bool(&[true])),
    ];
    let expected = Columnar::encode(&rows).unwrap();
    assert_eq!(
        Columnar::encode_columns::<Scalars>(1, &columns).unwrap(),
        expected
    );
    let mut out = expected.clone();
    let mut fail = |n, cols: &[ColumnInput<'_>], limits| {
        out.extend_from_slice(&expected);
        assert!(
            Columnar::encode_columns_into_with_limits::<Scalars>(n, cols, &mut out, limits)
                .is_err()
        );
        assert!(out.is_empty());
    };
    let limits = Limits::portable();
    fail(0, &columns, limits);
    fail(2, &columns, limits);
    fail(1, &columns[..10], limits);
    for input in [
        ColumnInput::new(9, ColumnData::F32(&[f32::INFINITY])),
        ColumnInput::new(9, ColumnData::F32(&[f32::NAN])),
        ColumnInput::new(9, ColumnData::U32(&[0])),
        columns[0],
    ] {
        let mut bad = columns;
        bad[8] = input;
        fail(1, &bad, limits);
    }
    let mut changed = columns;
    changed.swap(0, 1);
    fail(1, &changed, limits);
    changed = columns;
    changed[9] = ColumnInput::new(10, ColumnData::F64(&[f64::NEG_INFINITY]));
    fail(1, &changed, limits);
    for smaller in [
        Limits {
            max_frame_bytes: expected.len() - 1,
            ..limits
        },
        Limits {
            max_cells: 10,
            ..limits
        },
        Limits {
            max_rows: 0,
            ..limits
        },
        Limits {
            max_fields: 10,
            ..limits
        },
    ] {
        fail(1, &columns, smaller);
    }
    Columnar::encode_columns_into_with_limits::<Scalars>(
        1,
        &columns,
        &mut out,
        Limits {
            max_frame_bytes: expected.len(),
            max_row_storage: 0,
            ..limits
        },
    )
    .unwrap();
    assert_eq!(out, expected);
}

use custom_serializer::Presence::{self, Missing, Null, Value};

#[derive(Record, Debug, PartialEq)]
#[record(id = 316, version = 1)]
struct Line {
    #[field(id = 5, max_len = 4)]
    sku: String,
    #[field(id = 6)]
    units: Option<i16>,
    #[field(id = 7, max_len = 3)]
    memo: Presence<Vec<u8>>,
    #[field(id = 9)]
    stage: Presence<String>,
}

fn lines() -> [Line; 4] {
    [
        Line {
            sku: "".into(),
            units: None,
            memo: Missing,
            stage: Value("a".into()),
        },
        Line {
            sku: "α".into(),
            units: Some(-1),
            memo: Value(vec![]),
            stage: Null,
        },
        Line {
            sku: "💡".into(),
            units: Some(5),
            memo: Null,
            stage: Missing,
        },
        Line {
            sku: "A\0".into(),
            units: None,
            memo: Value(vec![0, 255, 32]),
            stage: Value("".into()),
        },
    ]
}

fn dense() -> [ColumnInput<'static>; 4] {
    [
        ColumnInput::new(5, ColumnData::Text(&["", "α", "💡", "A\0"])),
        ColumnInput::new(6, ColumnData::I16(&[-1, 5])).with_tags(&[1, 2, 2, 1]),
        ColumnInput::new(7, ColumnData::Bytes(&[b"", b"\0\xff "])).with_tags(&[0, 2, 1, 2]),
        ColumnInput::new(9, ColumnData::Text(&["a", ""])).with_tags(&[2, 1, 0, 2]),
    ]
}

#[test]
fn dense_columns_separate_missing_null_and_empty_and_enforce_value_limits() {
    let rows = lines();
    let inputs = dense();
    let expected = Columnar::encode(&rows).unwrap();
    let mut out = Columnar::encode_columns::<Line>(4, &inputs).unwrap();
    assert_eq!(out, expected);
    assert_eq!(Columnar::decode::<Line>(&out).unwrap(), rows);

    let limits = Limits {
        max_value_bytes: 4,
        ..Limits::portable()
    };
    for (ix, bad) in [
        (0, inputs[0].with_tags(&[2, 1, 2, 2])),
        (
            0,
            ColumnInput::new(5, ColumnData::Text(&["12345", "A", "B", "C"])),
        ),
        (1, inputs[1].with_tags(&[0, 2, 2, 1])),
        (1, inputs[1].with_tags(&[1, 1, 2, 1])),
        (1, inputs[1].with_tags(&[2, 2, 2, 1])),
        (2, inputs[2].with_tags(&[0, 2, 2])),
        (2, inputs[2].with_tags(&[0, 2, 2, 3])),
        (
            2,
            ColumnInput::new(7, ColumnData::Bytes(&[b"1234", b""])).with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            ColumnInput::new(9, ColumnData::Text(&["one", "two", "three", ""])),
        ),
        (
            3,
            ColumnInput::new(9, ColumnData::Text(&["one", "two", ""])),
        ),
    ] {
        let mut changed = inputs;
        changed[ix] = bad;
        out.extend_from_slice(b"previous");
        assert!(
            Columnar::encode_columns_into_with_limits::<Line>(4, &changed, &mut out, limits)
                .is_err(),
            "{bad:?}"
        );
        assert!(out.is_empty());
    }
    let all_present = [
        inputs[0].with_tags(&[2, 2, 2, 2]),
        ColumnInput::new(6, ColumnData::I16(&[0, 1, 2, 3])),
        ColumnInput::new(7, ColumnData::Bytes(&[b"", b"", b"", b""])),
        ColumnInput::new(9, ColumnData::Text(&["x"; 4])),
    ];
    Columnar::encode_columns_into_with_limits::<Line>(4, &all_present, &mut out, limits).unwrap();
    let mut expected = lines();
    for (i, r) in expected.iter_mut().enumerate() {
        r.units = Some(i as i16);
        r.memo = Value(vec![]);
        r.stage = Value("x".into());
    }
    assert_eq!(out, Columnar::encode(&expected).unwrap());
}

use custom_serializer::Kind;

fn packed<'a>(id: u16, kind: Kind, values: &'a [u8], offsets: Option<&'a [u8]>) -> ColumnInput<'a> {
    ColumnInput::new(
        id,
        ColumnData::LittleEndian {
            kind,
            values,
            offsets,
        },
    )
}

fn packed_lines() -> [ColumnInput<'static>; 4] {
    [
        packed(
            5,
            Kind::Text,
            b"\xce\xb1\xf0\x9f\x92\xa1A\0",
            Some(&[0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 6, 0, 0, 0, 8, 0, 0, 0]),
        ),
        packed(6, Kind::I16, b"\xff\xff\x05\0", None).with_tags(&[1, 2, 2, 1]),
        packed(
            7,
            Kind::Bytes,
            b"\0\xff ",
            Some(&[0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0]),
        )
        .with_tags(&[0, 2, 1, 2]),
        packed(
            9,
            Kind::Text,
            b"a",
            Some(&[0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]),
        )
        .with_tags(&[2, 1, 0, 2]),
    ]
}

#[test]
fn packed_input_checks_all_boundaries_and_rejects_trailing_data() {
    let expected = Columnar::encode(&lines()).unwrap();
    let mut inputs = packed_lines();
    let mut out = Columnar::encode_columns::<Line>(4, &inputs).unwrap();
    assert_eq!(out, expected);
    for (i, bad) in [
        (0, packed(5, Kind::Text, b"", None)),
        (0, packed(5, Kind::Text, b"", Some(&[0; 19]))),
        (0, packed(5, Kind::Text, b"", Some(&[0; 21]))),
        (0, packed(5, Kind::Text, b"\0", Some(&[0; 20]))),
        (1, packed(6, Kind::I16, &[0; 8], Some(&[]))),
        (1, packed(6, Kind::I16, &[0; 7], None)),
        (1, packed(6, Kind::I16, &[0; 9], None)),
        (1, packed(6, Kind::U16, &[0; 8], None)),
        (
            2,
            packed(
                7,
                Kind::Bytes,
                b"abcd",
                Some(&[0, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            packed(
                9,
                Kind::Text,
                b"ab",
                Some(&[1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            packed(
                9,
                Kind::Text,
                b"ab",
                Some(&[0, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            packed(
                9,
                Kind::Text,
                b"ab",
                Some(&[0, 0, 0, 0, 255, 255, 255, 255, 2, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            packed(
                9,
                Kind::Text,
                b"\xffb",
                Some(&[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
        (
            3,
            packed(
                9,
                Kind::Text,
                b"\xc3\xa9",
                Some(&[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]),
            )
            .with_tags(&[0, 2, 1, 2]),
        ),
    ] {
        inputs[i] = bad;
        out.extend_from_slice(b"previous frame");
        assert!(
            Columnar::encode_columns_into::<Line>(4, &inputs, &mut out).is_err(),
            "{bad:?}"
        );
        assert!(out.is_empty());
        inputs = packed_lines();
    }
    Columnar::encode_columns_into::<Line>(4, &inputs, &mut out).unwrap();
    assert_eq!(out, expected);
    let zeros = [
        packed(5, Kind::Text, b"", Some(&[0; 4])),
        packed(6, Kind::I16, b"", None),
        packed(7, Kind::Bytes, b"", Some(&[0; 4])),
        packed(9, Kind::Text, b"", Some(&[0; 4])),
    ];
    assert_eq!(
        Columnar::encode_columns::<Line>(0, &zeros).unwrap(),
        Columnar::encode::<Line>(&[]).unwrap()
    );
    inputs = packed_lines();
    inputs[3] = packed(9, Kind::Text, &[], Some(&[0; 4])).with_tags(&[0, 1, 0, 0]);
    let mut rows = lines();
    for (i, row) in rows.iter_mut().enumerate() {
        row.stage = if i == 1 { Null } else { Missing };
    }
    assert_eq!(
        Columnar::encode_columns::<Line>(4, &inputs).unwrap(),
        Columnar::encode(&rows).unwrap()
    );
}

#[test]
fn packed_scalars_check_boolean_and_float_domains() {
    let mut inputs = [
        packed(1, Kind::U8, &[0; 1], None),
        packed(2, Kind::U16, &[0; 2], None),
        packed(3, Kind::U32, &[0; 4], None),
        packed(4, Kind::U64, &[0; 8], None),
        packed(5, Kind::I8, &[0; 1], None),
        packed(6, Kind::I16, &[0; 2], None),
        packed(7, Kind::I32, &[0; 4], None),
        packed(8, Kind::I64, &[0; 8], None),
        packed(9, Kind::F32, &[0; 4], None),
        packed(10, Kind::F64, &[0; 8], None),
        packed(11, Kind::Bool, &[0; 1], None),
    ];
    let mut out = Columnar::encode_columns::<Scalars>(1, &inputs).unwrap();
    assert_eq!(Columnar::decode::<Scalars>(&out).unwrap().len(), 1);
    for (i, kind, value) in [
        (8, Kind::F32, &f32::NAN.to_le_bytes()[..]),
        (9, Kind::F64, &f64::INFINITY.to_le_bytes()),
        (10, Kind::Bool, &[2]),
    ] {
        let previous = inputs[i];
        inputs[i] = packed((i + 1) as u16, kind, value, None);
        assert!(Columnar::encode_columns_into::<Scalars>(1, &inputs, &mut out).is_err());
        assert!(out.is_empty());
        inputs[i] = previous;
    }
}

#[cfg(feature = "bindings")]
#[test]
fn runtime_schema_preserves_wire_order_checks_limits_and_recovers() {
    use custom_serializer::{General, Template};
    let expected = Columnar::encode(&lines()).unwrap();
    let template = Template::from_bytes(&General::encode::<Line>(&[]).unwrap()).unwrap();
    let inputs = packed_lines();
    let mut out = Vec::from(*b"previous");
    let limits = Limits::portable();
    for order in [inputs, dense()] {
        template
            .encode_columns_into(4, &order, &mut out, limits)
            .unwrap();
        assert_eq!(out, expected);
        let view = Columnar::view::<Line>(&out).unwrap();
        assert_eq!(view.len(), 4);
        assert_eq!(view.column(6).unwrap().values().count(), 4);
        assert!(template.validate_frame(&out, limits).is_err());
        assert!(template
            .encode_columns_into(
                4,
                &order,
                &mut out,
                Limits {
                    max_frame_bytes: expected.len() - 1,
                    ..limits
                }
            )
            .is_err());
        assert!(out.is_empty());
    }
    let mut bad = inputs;
    bad.swap(1, 2);
    assert!(template
        .encode_columns_into(4, &bad, &mut out, limits)
        .is_err());
    assert!(out.is_empty());
    let raised = Limits {
        max_frame_bytes: usize::MAX,
        max_rows: usize::MAX,
        max_cells: usize::MAX,
        ..limits
    };
    assert!(template
        .encode_columns_into(usize::MAX, &inputs, &mut out, raised)
        .is_err());
    assert!(out.is_empty());
    template
        .encode_columns_into(4, &inputs, &mut out, limits)
        .unwrap();
    assert_eq!(out, expected);
}
