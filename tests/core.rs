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
