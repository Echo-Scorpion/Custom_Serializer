//! Unsigned LEB128, ZigZag signed integers and canonical byte lengths.
use crate::{wire::take, Error, Field, Kind, Limits, Mode, Result, RowWriter, Value};

#[cfg_attr(not(debug_assertions), inline(always))]
fn number(input: &mut &[u8]) -> Result<u64> {
    let first = take(input, 1)?[0];
    if first < 128 {
        return Ok(u64::from(first));
    }
    let second = take(input, 1)?[0];
    if second == 0 {
        return Err(Error::Invalid("overlong varint"));
    }
    let low = u64::from(first & 127) | (u64::from(second & 127) << 7);
    if second < 128 {
        return Ok(low);
    }
    read_long(input, low)
}

fn read_long(input: &mut &[u8], mut value: u64) -> Result<u64> {
    for shift in (14..=63).step_by(7) {
        let b = take(input, 1)?[0];
        if shift == 63 && b > 1 {
            return Err(Error::Invalid("varint overflow"));
        }
        value |= ((b & 127) as u64) << shift;
        if b < 128 {
            if b == 0 {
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

impl<const L: u8> RowWriter<'_, L> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn compact(&mut self, field: Field, v: Value<'_>) -> Result<bool> {
        let (n, bytes) = match (field.kind, v) {
            (Kind::U8, Value::U8(x)) => (u64::from(x), &[][..]),
            (Kind::U16, Value::U16(x)) => (u64::from(x), &[][..]),
            (Kind::U32, Value::U32(x)) => (u64::from(x), &[][..]),
            (Kind::U64, Value::U64(x)) => (x, &[][..]),
            (Kind::I8, Value::I8(x)) => (zig(i64::from(x)), &[][..]),
            (Kind::I16, Value::I16(x)) => (zig(i64::from(x)), &[][..]),
            (Kind::I32, Value::I32(x)) => (zig(i64::from(x)), &[][..]),
            (Kind::I64, Value::I64(x)) => (zig(x), &[][..]),
            (Kind::Text, Value::Text(s)) => (length(self.limits, field, s.len())?, s.as_bytes()),
            (Kind::Bytes, Value::Bytes(b)) => (length(self.limits, field, b.len())?, b),
            _ => return Ok(false),
        };
        self.variable(field, n, bytes)?;
        Ok(true)
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn variable(&mut self, field: Field, n: u64, bytes: &[u8]) -> Result<()> {
        let mode = usize::from(field.mode != Mode::Required);
        let size = if n < 128 {
            1
        } else if n < 16384 {
            2
        } else {
            (64 - n.leading_zeros()).div_ceil(7) as usize
        };
        let slot = self.window(
            (mode + size)
                .checked_add(bytes.len())
                .ok_or(Error::Capacity)?,
        )?;
        if mode == 1 {
            slot[0] = 2
        }
        let (value, tail) = slot[mode..].split_at_mut(size);
        match value {
            [a] => *a = n as u8,
            [a, b] => {
                *a = n as u8 | 128;
                *b = (n >> 7) as u8;
            }
            _ => long_varint(value, n),
        }
        tail.copy_from_slice(bytes);
        Ok(())
    }
}

#[inline]
fn length(limits: Limits, field: Field, len: usize) -> Result<u64> {
    field.check_value(len, limits)?;
    Ok(u32::try_from(len).map_err(|_| Error::Capacity)?.into())
}

fn long_varint(out: &mut [u8], mut n: u64) {
    // The slice length is the exact number of seven-bit groups.
    let (last, prefix) = out.split_last_mut().unwrap();
    for b in prefix {
        *b = n as u8 | 128;
        n >>= 7;
    }
    *last = n as u8;
}

#[cfg_attr(not(debug_assertions), inline(always))]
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
