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
