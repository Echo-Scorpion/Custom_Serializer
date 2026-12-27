#![cfg(feature = "derive")]
use custom_serializer::{Adapter, Error, General, Kind, Record, Result, Value};

struct Hundredths;
impl<'a> Adapter<'a, i32> for Hundredths {
    const KIND: Kind = Kind::I64;
    const TAG: u32 = 192;
    fn as_value(n: &i32) -> Result<Value<'_>> {
        Ok(Value::I64(i64::from(*n) * 100))
    }
    fn from_value(v: Value<'a>) -> Result<i32> {
        match v {
            Value::I64(n) if n % 100 == 0 => {
                i32::try_from(n / 100).map_err(|_| Error::Invalid("amount"))
            }
            _ => Err(Error::Invalid("amount")),
        }
    }
}
#[derive(Record, Debug, PartialEq)]
#[record(id = 91, version = 4)]
struct Cents {
    #[field(id=2,with=Hundredths)]
    whole: i32,
}
#[derive(Record, Debug, PartialEq)]
#[record(id = 91, version = 4)]
struct Raw {
    #[field(id = 2, tag = 192)]
    cents: i64,
}

#[test]
fn adapters_share_descriptors_and_reject_inexact_conversion() {
    let buf = General::encode(&[Cents { whole: 42 }]).unwrap();
    assert_eq!(General::decode::<Raw>(&buf).unwrap(), [Raw { cents: 4200 }]);
    let bad = General::encode(&[Raw { cents: 4201 }]).unwrap();
    assert!(General::decode::<Cents>(&bad).is_err());
    let mut wrong = buf;
    wrong[32..36].copy_from_slice(&191u32.to_le_bytes());
    assert_eq!(General::decode::<Cents>(&wrong), Err(Error::SchemaMismatch));
}
