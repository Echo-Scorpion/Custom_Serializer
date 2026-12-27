//! Exercise the library without the optional macro or any extra layout.
use custom_serializer::{
    decode, Error, Field, General, Goal, Kind, Layout, Limits, Mode, Record, Result, RowReader,
    Schema, Value, Wire,
};

#[derive(Debug, PartialEq)]
struct Count(u16);

impl<'a> Record<'a> for Count {
    const SCHEMA: Schema = Schema {
        id: 37,
        version: 2,
        fields: &[Field {
            id: 2,
            kind: Kind::U16,
            mode: Mode::Required,
            max_len: 0,
            tag: 0,
        }],
    };
    fn field(&self, index: usize) -> Result<Value<'_>> {
        match index {
            0 => self.0.as_value(),
            _ => Err(Error::SchemaMismatch),
        }
    }
    fn read<const L: u8>(input: &mut RowReader<'_, 'a, L>) -> Result<Self> {
        Ok(Self(u16::from_value(input.cell(Self::SCHEMA.fields[0])?)?))
    }
}

#[test]
fn change_detection_preserves_types_contents_and_presence() {
    use Value::*;
    // Distinct types with the same number must never compare equal on the wire.
    let values = [
        U8(1),
        U16(1),
        U32(1),
        U64(1),
        I8(1),
        I16(1),
        I32(1),
        I64(1),
        F32(1.0),
        F64(1.0),
        F32(0.0),
        F32(-0.0),
        F64(0.0),
        F64(-0.0),
        Bool(true),
        Bool(false),
        Text(""),
        Text("ø"),
        Text("ö"),
        Bytes(&[]),
        Bytes(&[0, 1]),
        Bytes(&[0, 2]),
        Missing,
        Null,
    ];
    for (i, a) in values.iter().copied().enumerate() {
        for (j, b) in values.iter().copied().enumerate() {
            assert_eq!(a.wire_eq(b), i == j, "{a:?} and {b:?}");
        }
    }
    for value in [F32(f32::INFINITY), F64(f64::NEG_INFINITY), F64(f64::NAN)] {
        assert!(!value.wire_eq(value));
    }
}

#[test]
fn change_detection_checks_every_byte_in_text_and_binary_values() {
    for n in (0..=70).chain([127, 128, 129, 1024]) {
        let original = vec![b'x'; n];
        let mut changed = original.clone();
        let bytes = Value::Bytes(&original);
        let text = Value::Text(std::str::from_utf8(&original).unwrap());
        assert!(bytes.wire_eq(Value::Bytes(&changed)));
        assert!(text.wire_eq(Value::Text(std::str::from_utf8(&changed).unwrap())));
        for i in 0..n {
            changed[i] = b'y';
            assert!(!bytes.wire_eq(Value::Bytes(&changed)), "offset {i} in {n}");
            assert!(!text.wire_eq(Value::Text(std::str::from_utf8(&changed).unwrap())));
            changed[i] = b'x';
        }
        changed.push(b'x');
        assert!(!bytes.wire_eq(Value::Bytes(&changed)));
        assert!(!text.wire_eq(Value::Text(std::str::from_utf8(&changed).unwrap())));
    }
}

#[test]
fn manual_record_matches_the_v1_wire_format() {
    let expected = [
        67, 83, 70, 49, 1, 0, 1, 0, 37, 0, 0, 0, 2, 0, 0, 0, 2, 0, 0, 0, 4, 0, 0, 0, 2, 0, 2, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 52, 18,
    ];
    let rows = [Count(0), Count(0x1234)];
    assert!(rows[0].wire_eq(&Count(0)).unwrap());
    assert!(!rows[0].wire_eq(&rows[1]).unwrap());
    assert_eq!(General::encode(&rows).unwrap(), expected);
    assert_eq!(decode::<Count>(&expected).unwrap(), rows);
    let mut existing = vec![Count(99)];
    General::decode_into(&expected, &mut existing).unwrap();
    assert_eq!(existing, rows);
}

#[test]
fn disabled_layouts_are_recognized_but_never_silently_substituted() {
    for layout in [Layout::Fixed, Layout::Columnar, Layout::Compact]
        .into_iter()
        .filter(|l| !l.enabled())
    {
        let prefix = [67, 83, 70, 49, layout as u8];
        assert_eq!(Layout::peek(&prefix), Ok(layout));
        assert_eq!(
            Layout::select::<Count>(Goal::Default, &[layout]),
            Err(Error::NoCommonLayout)
        );
        assert_eq!(
            decode::<Count>(&prefix),
            Err(Error::UnsupportedLayout(layout as u8))
        );
        let mut output = vec![2, 3, 4];
        assert_eq!(
            layout.encode_into(&[Count(5)], &mut output, Limits::default()),
            Err(Error::UnsupportedLayout(layout as u8))
        );
        assert!(output.is_empty());
    }
}

#[test]
fn decoding_one_requires_exactly_one_complete_record() {
    let one = General::encode(&[Count(43)]).unwrap();
    assert_eq!(General::decode_one::<Count>(&one).unwrap(), Count(43));
    for invalid in [
        General::encode::<Count>(&[]).unwrap(),
        General::encode(&[Count(43), Count(44)]).unwrap(),
    ] {
        assert_eq!(
            General::decode_one::<Count>(&invalid),
            Err(Error::Invalid("expected one record")),
        );
    }
    let limits = Limits {
        max_row_storage: 1,
        ..Limits::default()
    };
    assert_eq!(
        General::decode_one_with_limits::<Count>(&one, limits),
        Err(Error::Limit("row storage"))
    );
    let mut extra = one;
    extra[20..24].copy_from_slice(&3_u32.to_le_bytes());
    extra.push(0);
    assert_eq!(
        General::decode_one::<Count>(&extra),
        Err(Error::Invalid("trailing bytes"))
    );
}

#[test]
fn a_checked_index_can_read_and_copy_parts_of_a_variable_frame() {
    let rows = [Count(2), Count(400), Count(17)];
    let frame = General::encode(&rows).unwrap();
    let index = General::index::<Count>(&frame).unwrap();
    assert_eq!(index.len(), 3);
    assert!(!index.is_empty());
    assert_eq!(index.get(1).unwrap(), Some(Count(400)));
    assert_eq!(index.get(3).unwrap(), None);
    assert_eq!(index.get(usize::MAX).unwrap(), None);
    assert_eq!(
        index.copy_range(1..3).unwrap(),
        General::encode(&rows[1..]).unwrap()
    );
    assert_eq!(
        index.copy_range(3..3).unwrap(),
        General::encode::<Count>(&[]).unwrap()
    );
    let mut dest = vec![2; 100];
    let start = 2;
    for invalid in [start..1, 0..4, 3..usize::MAX, 4..4] {
        dest.push(42);
        assert!(index.copy_range_into(invalid, &mut dest).is_err());
        assert!(dest.is_empty());
        index.copy_range_into(1..3, &mut dest).unwrap();
        assert_eq!(dest, General::encode(&rows[1..]).unwrap());
    }
    let empty = General::encode::<Count>(&[]).unwrap();
    let idx = General::index::<Count>(&empty).unwrap();
    assert!(idx.is_empty());
    assert_eq!(idx.copy_range(0..0).unwrap(), empty);
}

#[test]
fn index_charges_offsets_and_one_record_against_the_storage_limit() {
    let data = General::encode(&[Count(8), Count(9), Count(7)]).unwrap();
    let mut limits = Limits {
        max_row_storage: 3 * 4 + std::mem::size_of::<Count>(),
        ..Limits::default()
    };
    assert!(General::index_with_limits::<Count>(&data, limits).is_ok());
    limits.max_row_storage -= 1;
    assert!(matches!(
        General::index_with_limits::<Count>(&data, limits),
        Err(Error::Limit(_))
    ));
    limits.max_row_storage = 0;
    assert!(
        General::index_with_limits::<Count>(&General::encode::<Count>(&[]).unwrap(), limits)
            .is_ok()
    );
}
