//! Unsigned LEB128, ZigZag signed integers and canonical byte lengths.
use crate::{wire::take, Error, Field, Kind, Limits, Result, Value};

#[inline]
fn var(out: &mut Vec<u8>, mut v: u64) {
    while v >= 128 {
        out.push(v as u8 | 128);
        v >>= 7;
    }
    out.push(v as u8)
}
#[inline]
fn number(input: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..=63).step_by(7) {
        let b = take(input, 1)?[0];
        if shift == 63 && b > 1 {
            return Err(Error::Invalid("varint overflow"));
        }
        value |= ((b & 127) as u64) << shift;
        if b < 128 {
            if shift > 0 && b == 0 {
                return Err(Error::Invalid("overlong varint"));
            }
            return Ok(value);
        }
    }
    Err(Error::Invalid("varint"))
}
#[inline]
fn zig(v: i64) -> u64 {
    ((v as u64) << 1) ^ ((v >> 63) as u64)
}
#[inline]
fn unzig(v: u64) -> i64 {
    ((v >> 1) as i64) ^ -((v & 1) as i64)
}

pub(crate) fn put(out: &mut Vec<u8>, kind: Kind, v: Value<'_>) -> Result<bool> {
    match (kind, v) {
        (Kind::U8, Value::U8(n)) => var(out, u64::from(n)),
        (Kind::U16, Value::U16(n)) => var(out, u64::from(n)),
        (Kind::U32, Value::U32(n)) => var(out, u64::from(n)),
        (Kind::U64, Value::U64(n)) => var(out, n),
        (Kind::I8, Value::I8(n)) => var(out, zig(i64::from(n))),
        (Kind::I16, Value::I16(n)) => var(out, zig(i64::from(n))),
        (Kind::I32, Value::I32(n)) => var(out, zig(i64::from(n))),
        (Kind::I64, Value::I64(n)) => var(out, zig(n)),
        (Kind::Text, Value::Text(s)) => blob(out, s.as_bytes())?,
        (Kind::Bytes, Value::Bytes(b)) => blob(out, b)?,
        _ => return Ok(false),
    }
    Ok(true)
}
fn blob(out: &mut Vec<u8>, v: &[u8]) -> Result<()> {
    var(
        out,
        u32::try_from(v.len()).map_err(|_| Error::Capacity)?.into(),
    );
    out.extend_from_slice(v);
    Ok(())
}
pub(crate) fn get<'a>(input: &mut &'a [u8], f: Field, limits: Limits) -> Result<Option<Value<'a>>> {
    let invalid = |_| Error::Invalid("integer range");
    Ok(Some(match f.kind {
        Kind::U8 => Value::U8(u8::try_from(number(input)?).map_err(invalid)?),
        Kind::U16 => Value::U16(u16::try_from(number(input)?).map_err(invalid)?),
        Kind::U32 => Value::U32(u32::try_from(number(input)?).map_err(invalid)?),
        Kind::U64 => Value::U64(number(input)?),
        Kind::I8 => Value::I8(i8::try_from(unzig(number(input)?)).map_err(invalid)?),
        Kind::I16 => Value::I16(i16::try_from(unzig(number(input)?)).map_err(invalid)?),
        Kind::I32 => Value::I32(i32::try_from(unzig(number(input)?)).map_err(invalid)?),
        Kind::I64 => Value::I64(unzig(number(input)?)),
        Kind::Bytes | Kind::Text => {
            let n = u32::try_from(number(input)?).map_err(invalid)? as usize;
            f.check_value(n, limits)?;
            let bytes = take(input, n)?;
            if f.kind == Kind::Text {
                Value::Text(core::str::from_utf8(bytes).map_err(|_| Error::Invalid("UTF-8"))?)
            } else {
                Value::Bytes(bytes)
            }
        }
        _ => return Ok(None),
    }))
}
