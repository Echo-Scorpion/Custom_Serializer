use crate::{Error, Field, Kind, Limits, Mode, Record, Result, Schema, Value};

pub(crate) const HEADER: usize = 24;

pub(crate) fn len32(len: usize) -> Result<[u8; 4]> {
    Ok(u32::try_from(len)
        .map_err(|_| Error::Capacity)?
        .to_le_bytes())
}

fn descriptor(f: Field) -> [u8; 12] {
    let mut bytes = [0u8; 12];
    bytes[..2].copy_from_slice(&f.id.to_le_bytes());
    bytes[2] = f.kind as u8;
    bytes[3] = f.mode as u8;
    bytes[4..8].copy_from_slice(&f.max_len.to_le_bytes());
    bytes[8..].copy_from_slice(&f.tag.to_le_bytes());
    bytes
}

fn header<const L: u8>(schema: Schema, count: usize, out: &mut Vec<u8>) -> Result<()> {
    out.extend_from_slice(b"CSF1");
    out.extend_from_slice(&[L, 0]);
    out.extend_from_slice(
        &u16::try_from(schema.fields.len())
            .map_err(|_| Error::Capacity)?
            .to_le_bytes(),
    );
    out.extend_from_slice(&schema.id.to_le_bytes());
    out.extend_from_slice(&schema.version.to_le_bytes());
    out.extend_from_slice(&len32(count)?);
    out.extend_from_slice(&[0; 4]);
    for f in schema.fields {
        out.extend_from_slice(&descriptor(*f))
    }
    Ok(())
}

pub(crate) fn put<const L: u8>(
    out: &mut Vec<u8>,
    f: Field,
    v: Value<'_>,
    limits: Limits,
) -> Result<()> {
    let start = out.len();
    put_plain::<L>(out, f, v, limits)?;
    if L == 2 {
        let end = start
            .checked_add(f.slot()?)
            .and_then(|n| n.checked_add(usize::from(f.mode != Mode::Required)))
            .ok_or(Error::Capacity)?;
        if out.len() > end {
            return Err(Error::Limit("declared field width"));
        }
        out.resize(end, 0);
    }
    Ok(())
}
fn put_plain<const L: u8>(out: &mut Vec<u8>, f: Field, v: Value<'_>, limits: Limits) -> Result<()> {
    if matches!(v,Value::F32(n) if !n.is_finite()) || matches!(v,Value::F64(n) if !n.is_finite()) {
        return Err(Error::Invalid("non-finite number"));
    }
    let size = match v {
        Value::Text(s) => s.len(),
        Value::Bytes(s) => s.len(),
        _ => 0,
    };
    if size != 0 {
        f.check_value(size, limits)?;
        limits.frame(out.len().checked_add(size).ok_or(Error::Capacity)?)?;
    }
    if f.mode != Mode::Required {
        match v {
            Value::Missing if f.mode == Mode::Optional => {
                out.push(0);
                return Ok(());
            }
            Value::Null => {
                out.push(1);
                return Ok(());
            }
            _ => out.push(2),
        }
    }
    #[cfg(feature = "compact")]
    if L == 4 && crate::compact::put(out, f.kind, v)? {
        return Ok(());
    }
    match (f.kind, v) {
        (Kind::U8, Value::U8(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::U16, Value::U16(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::U32, Value::U32(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::U64, Value::U64(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::I8, Value::I8(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::I16, Value::I16(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::I32, Value::I32(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::I64, Value::I64(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::F32, Value::F32(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::F64, Value::F64(n)) => out.extend_from_slice(&n.to_le_bytes()),
        (Kind::Bool, Value::Bool(b)) => out.push(u8::from(b)),
        (Kind::Bytes, Value::Bytes(s)) => {
            out.extend_from_slice(&len32(s.len())?);
            out.extend_from_slice(s);
        }
        (Kind::Text, Value::Text(s)) => {
            out.extend_from_slice(&len32(s.len())?);
            out.extend_from_slice(s.as_bytes());
        }
        _ => return Err(Error::SchemaMismatch),
    }
    Ok(())
}

pub(crate) fn encode<'a, R: Record<'a>, const L: u8>(
    rows: &[R],
    out: &mut Vec<u8>,
    limits: Limits,
) -> Result<()> {
    R::SCHEMA.validate()?;
    let fields = R::SCHEMA.fields;
    limits.check(rows.len(), fields.len())?;
    let start = HEADER + 12 * fields.len();
    limits.frame(start)?;
    let estimate = if L == 2 {
        let total = R::SCHEMA
            .fixed_width()?
            .checked_mul(rows.len())
            .and_then(|n| start.checked_add(n))
            .ok_or(Error::Capacity)?;
        limits.frame(total)?;
        total
    } else {
        start.saturating_add(rows.len().saturating_mul(fields.len()).saturating_mul(8))
    };
    out.try_reserve(estimate.min(limits.max_frame_bytes))?;
    header::<L>(R::SCHEMA, rows.len(), out)?;
    #[cfg(feature = "columnar")]
    if L == 3 {
        crate::columnar::encode(rows, out, limits)?
    }
    if L != 3 {
        for row in rows {
            for (idx, f) in fields.iter().enumerate() {
                put::<L>(out, *f, row.field(idx)?, limits)?;
                limits.frame(out.len())?;
            }
        }
    }
    let len = len32(out.len() - start)?;
    out[20..HEADER].copy_from_slice(&len);
    Ok(())
}

pub(crate) fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (v, tail) = data.split_at_checked(len).ok_or(Error::Truncated)?;
    *data = tail;
    Ok(v)
}
pub(crate) fn word(data: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(data, 4)?.try_into().unwrap()))
}
pub(crate) fn get<'a, const L: u8>(
    data: &mut &'a [u8],
    f: Field,
    limits: Limits,
) -> Result<Value<'a>> {
    if L == 2 {
        let len = f
            .slot()?
            .checked_add(usize::from(f.mode != Mode::Required))
            .ok_or(Error::Capacity)?;
        let mut slot = take(data, len)?;
        let value = get_plain::<L>(&mut slot, f, limits)?;
        if slot.iter().any(|&b| b != 0) {
            return Err(Error::Invalid("slot padding"));
        }
        return Ok(value);
    }
    get_plain::<L>(data, f, limits)
}
fn get_plain<'a, const L: u8>(data: &mut &'a [u8], f: Field, limits: Limits) -> Result<Value<'a>> {
    if f.mode != Mode::Required {
        match take(data, 1)?[0] {
            0 if f.mode == Mode::Optional => return Ok(Value::Missing),
            1 => return Ok(Value::Null),
            2 => {}
            _ => return Err(Error::Invalid("presence")),
        }
    }
    #[cfg(feature = "compact")]
    if L == 4 {
        if let Some(v) = crate::compact::get(data, f, limits)? {
            return Ok(v);
        }
    }
    Ok(match f.kind {
        Kind::U8 => Value::U8(u8::from_le_bytes(take(data, 1)?.try_into().unwrap())),
        Kind::U16 => Value::U16(u16::from_le_bytes(take(data, 2)?.try_into().unwrap())),
        Kind::U32 => Value::U32(u32::from_le_bytes(take(data, 4)?.try_into().unwrap())),
        Kind::U64 => Value::U64(u64::from_le_bytes(take(data, 8)?.try_into().unwrap())),
        Kind::I8 => Value::I8(i8::from_le_bytes(take(data, 1)?.try_into().unwrap())),
        Kind::I16 => Value::I16(i16::from_le_bytes(take(data, 2)?.try_into().unwrap())),
        Kind::I32 => Value::I32(i32::from_le_bytes(take(data, 4)?.try_into().unwrap())),
        Kind::I64 => Value::I64(i64::from_le_bytes(take(data, 8)?.try_into().unwrap())),
        Kind::F32 => {
            let value = f32::from_le_bytes(take(data, 4)?.try_into().unwrap());
            if !value.is_finite() {
                return Err(Error::Invalid("non-finite number"));
            }
            Value::F32(value)
        }
        Kind::F64 => {
            let value = f64::from_le_bytes(take(data, 8)?.try_into().unwrap());
            if !value.is_finite() {
                return Err(Error::Invalid("non-finite number"));
            }
            Value::F64(value)
        }
        Kind::Bool => Value::Bool(match take(data, 1)?[0] {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid("boolean")),
        }),
        Kind::Bytes => {
            let n = word(data)? as usize;
            f.check_value(n, limits)?;
            Value::Bytes(take(data, n)?)
        }
        Kind::Text => {
            let n = word(data)? as usize;
            f.check_value(n, limits)?;
            Value::Text(core::str::from_utf8(take(data, n)?).map_err(|_| Error::Invalid("UTF-8"))?)
        }
    })
}

pub(crate) fn parse<const L: u8>(
    data: &mut &[u8],
    schema: Schema,
    limits: Limits,
) -> Result<usize> {
    if take(data, 4)? != b"CSF1" {
        return Err(Error::Magic);
    }
    if take(data, 2)? != [L, 0] {
        return Err(Error::LayoutMismatch);
    }
    let fields = u16::from_le_bytes(take(data, 2)?.try_into().unwrap()) as usize;
    if fields != schema.fields.len() || word(data)? != schema.id || word(data)? != schema.version {
        return Err(Error::SchemaMismatch);
    }
    let count = word(data)? as usize;
    limits.check(count, fields)?;
    let len = word(data)? as usize;
    for f in schema.fields {
        if take(data, 12)? != descriptor(*f) {
            return Err(Error::SchemaMismatch);
        }
    }
    if data.len() != len {
        return Err(Error::Invalid("payload length"));
    }
    Ok(count)
}

pub(crate) fn decode<'a, R: Record<'a>, const L: u8>(
    mut data: &'a [u8],
    limits: Limits,
) -> Result<Vec<R>> {
    limits.frame(data.len())?;
    R::SCHEMA.validate()?;
    let count = parse::<L>(&mut data, R::SCHEMA, limits)?;
    if L == 2 && R::SCHEMA.fixed_width()?.checked_mul(count) != Some(data.len()) {
        return Err(Error::Invalid("fixed payload length"));
    }
    limits.storage::<R>(count)?;
    #[cfg(feature = "columnar")]
    if L == 3 {
        return crate::columnar::decode(data, count, limits);
    }
    if data.len() < count * R::SCHEMA.fields.len() {
        return Err(Error::Truncated);
    }
    let mut rows = Vec::new();
    rows.try_reserve_exact(count)?;
    for _ in 0..count {
        let mut fields = R::SCHEMA.fields.iter();
        rows.push(R::read(|| {
            get::<L>(
                &mut data,
                *fields.next().ok_or(Error::SchemaMismatch)?,
                limits,
            )
        })?);
        if fields.next().is_some() {
            return Err(Error::SchemaMismatch);
        }
    }
    if !data.is_empty() {
        return Err(Error::Invalid("trailing bytes"));
    }
    Ok(rows)
}
