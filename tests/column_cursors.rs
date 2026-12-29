#![cfg(feature = "columnar")]

use custom_serializer::{
    Columnar, Error, Field, Kind, Limits, Mode, Record, Result, RowReader, Schema, Value,
};

// A manual record also exercises the descriptor path without a derive cache.
#[derive(Clone, Debug, PartialEq)]
struct Flags<const N: usize>([bool; N]);

impl<const N: usize> Flags<N> {
    const FIELDS: [Field; N] = {
        let mut fields = [Field {
            id: 1,
            kind: Kind::Bool,
            mode: Mode::Required,
            max_len: 0,
            tag: 0,
        }; N];
        let mut i = 0;
        while i < N {
            fields[i].id = (i + 1) as u16;
            i += 1;
        }
        fields
    };
}

impl<'a, const N: usize> Record<'a> for Flags<N> {
    const SCHEMA: Schema = Schema {
        id: 313,
        version: 1,
        fields: &Self::FIELDS,
    };

    fn field(&self, index: usize) -> Result<Value<'_>> {
        self.0
            .get(index)
            .copied()
            .map(Value::Bool)
            .ok_or(Error::SchemaMismatch)
    }

    fn read<const L: u8>(reader: &mut RowReader<'_, 'a, L>) -> Result<Self> {
        let mut flags = [false; N];
        for (flag, field) in flags.iter_mut().zip(Self::FIELDS) {
            let Value::Bool(value) = reader.cell(field)? else {
                return Err(Error::SchemaMismatch);
            };
            *flag = value;
        }
        Ok(Self(flags))
    }
}

fn check_batch_at_width<const N: usize>() {
    let expected = [
        Flags(std::array::from_fn(|i| i % 2 == 0)),
        Flags([false; N]),
        Flags([true; N]),
    ];
    let frame = Columnar::encode(&expected).unwrap();
    let mut destination = expected.to_vec();
    destination.reverse();
    let address = destination.as_ptr();
    Columnar::decode_into(&frame, &mut destination).unwrap();
    assert_eq!(destination, expected);
    assert_eq!(address, destination.as_ptr());
    assert_eq!(Columnar::decode::<Flags<N>>(&frame).unwrap(), expected);

    let denied = Limits {
        max_row_storage: 0,
        ..Limits::default()
    };
    let directory = 24 + 12 * N;
    let mut invalid = frame.clone();
    invalid[directory + 4 * (N + 1)] = 2;
    assert_eq!(
        Columnar::decode_into_with_limits(&invalid, &mut destination, denied),
        Err(Error::Limit("row storage"))
    );
    assert!(destination.is_empty());
    assert_eq!(
        Columnar::decode::<Flags<N>>(&invalid),
        Err(Error::Invalid("boolean"))
    );

    // The last internal boundary shortens the penultimate column. Report
    // it before charging row storage or calling a reader on the bad first cell.
    invalid[directory + 4 * (N - 1)] -= 1;
    assert_eq!(
        Columnar::decode_into_with_limits(&invalid, &mut destination, denied),
        Err(Error::Truncated)
    );
    assert!(destination.is_empty());
    assert_eq!(
        Columnar::decode::<Flags<N>>(&invalid),
        Err(Error::Truncated)
    );
    assert_eq!(
        Columnar::view::<Flags<N>>(&invalid).err(),
        Some(Error::Truncated)
    );

    Columnar::decode_into(&frame, &mut destination).unwrap();
    assert_eq!(destination, expected);
    let empty = Columnar::encode::<Flags<N>>(&[]).unwrap();
    Columnar::decode_into_with_limits(&empty, &mut destination, denied).unwrap();
    assert!(destination.is_empty());
}

#[test]
fn validate_all_column_boundaries_before_constructing_a_batch() {
    check_batch_at_width::<15>();
    check_batch_at_width::<16>();
    check_batch_at_width::<17>();
}
