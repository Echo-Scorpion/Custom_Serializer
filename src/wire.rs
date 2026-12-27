use crate::{Error, Field, Kind, Limits, Mode, Record, Result, Schema, Value};

pub(crate) const HEADER: usize = 24;
/// A checked destination for generated field writers.
#[doc(hidden)]
pub struct RowWriter<'out, const L: u8> {
    pub(crate) out: &'out mut Vec<u8>,
    pub(crate) cursor: usize,
    pub(crate) limits: Limits,
}
impl<const L: u8> RowWriter<'_, L> {
    #[inline(always)]
    pub fn cell(&mut self, field: Field, value: Value<'_>) -> Result<()> {
        self.store(field, value)
    }
}

#[inline(always)]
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

pub(crate) fn header<const L: u8>(schema: Schema, count: usize, out: &mut Vec<u8>) -> Result<()> {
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
    out.resize(estimate.min(limits.max_frame_bytes), 0);
    let mut writer = RowWriter::<L> {
        out,
        limits,
        cursor: start,
    };
    #[cfg(feature = "columnar")]
    if L == 3 {
        crate::columnar::encode(rows, &mut writer)?;
    }
    if L != 3 {
        for row in rows {
            row.visit(&mut writer)?;
        }
    }
    writer.out.truncate(writer.cursor);
    let len = len32(out.len() - start)?;
    out[20..HEADER].copy_from_slice(&len);
    Ok(())
}

#[inline(always)]
pub(crate) fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (v, tail) = data.split_at_checked(len).ok_or(Error::Truncated)?;
    *data = tail;
    Ok(v)
}
#[inline(always)]
pub(crate) fn word(data: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(data, 4)?.try_into().unwrap()))
}
// Compare blocks of zeroes using the standard library's slice equality.
#[inline]
fn zero_padding(bytes: &[u8]) -> bool {
    const ZERO: [u8; 64] = [0; 64];
    bytes.chunks(64).all(|s| s == &ZERO[..s.len()])
}

#[inline(always)]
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
        if !slot.is_empty() && !zero_padding(slot) {
            return Err(Error::Invalid("slot padding"));
        }
        return Ok(value);
    }
    get_plain::<L>(data, f, limits)
}
#[inline(always)]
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
    data: &'a [u8],
    limits: Limits,
) -> Result<Vec<R>> {
    decode_as::<R, L>(data, limits, R::SCHEMA)
}
#[inline]
pub(crate) fn decode_as<'a, R: Record<'a>, const L: u8>(
    data: &'a [u8],
    limits: Limits,
    source: Schema,
) -> Result<Vec<R>> {
    let mut rows = Vec::new();
    read_batch::<R, L, false>(data, limits, source, &mut rows)?;
    Ok(rows)
}

pub(crate) fn read_batch<'a, R: Record<'a>, const L: u8, const REUSE: bool>(
    mut data: &'a [u8],
    limits: Limits,
    source: Schema,
    rows: &mut Vec<R>,
) -> Result<()> {
    limits.frame(data.len())?;
    R::SCHEMA.validate()?;
    let count = parse::<L>(&mut data, source, limits)?;
    limits.check(count, R::SCHEMA.fields.len())?;
    if L == 2 && source.fixed_width()?.checked_mul(count) != Some(data.len()) {
        return Err(Error::Invalid("fixed payload length"));
    }
    limits.storage::<R>(count)?;
    #[cfg(feature = "columnar")]
    if L == 3 {
        return crate::columnar::decode::<R, REUSE>(data, count, limits, source, rows);
    }
    if data.len() < count * source.fields.len() {
        return Err(Error::Truncated);
    }
    let mut reader = RowReader::<L> {
        row: &mut data,
        columns: &mut [],
        present: source.fields.len(),
        limits,
        index: 0,
    };
    reader.fill::<R, REUSE>(rows, count)?;
    if !data.is_empty() {
        return Err(Error::Invalid("trailing bytes"));
    }
    Ok(())
}

/// Cursor used by generated record implementations. Only the library creates
/// readers, after checking layout, descriptors and compatibility.
#[doc(hidden)]
pub struct RowReader<'r, 'a, const L: u8> {
    pub(crate) row: &'r mut &'a [u8],
    pub(crate) columns: &'r mut [&'a [u8]],
    pub(crate) present: usize,
    pub(crate) limits: Limits,
    pub(crate) index: usize,
}
impl<'a, const L: u8> RowReader<'_, 'a, L> {
    #[inline(always)]
    pub fn cell(&mut self, field: Field) -> Result<Value<'a>> {
        let i = self.index;
        self.index += 1;
        if i >= self.present {
            return Ok(Value::Missing);
        }
        if L == 3 {
            let col = self.columns.get_mut(i).ok_or(Error::SchemaMismatch)?;
            get::<L>(col, field, self.limits)
        } else {
            get::<L>(self.row, field, self.limits)
        }
    }

    #[inline(always)]
    pub(crate) fn fill<R: Record<'a>, const REUSE: bool>(
        &mut self,
        rows: &mut Vec<R>,
        count: usize,
    ) -> Result<()> {
        if REUSE {
            rows.truncate(count);
        }
        rows.try_reserve_exact(count - rows.len())?;
        if REUSE {
            for row in rows.iter_mut() {
                self.index = 0;
                row.read_into(self)?;
                self.check_count::<R>()?;
            }
        }
        for _ in rows.len()..count {
            self.index = 0;
            let row = R::read(self)?;
            self.check_count::<R>()?;
            rows.push(row);
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn check_count<R: Record<'a>>(&self) -> Result<()> {
        if self.index != R::SCHEMA.fields.len() {
            return Err(Error::SchemaMismatch);
        }
        Ok(())
    }
}
