//! Direct row writes into zero-initialized storage. A failed write is
//! discarded by the public entry point. No partial bytes escape.
use crate::{Error, Field, Kind, Mode, Result, RowWriter, Value};

impl<const L: u8> RowWriter<'_, L> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn store(&mut self, field: Field, v: Value<'_>) -> Result<()> {
        #[cfg(feature = "compact")]
        if L == crate::layout::COMPACT && self.compact(field, v)? {
            return Ok(());
        }
        match (field.kind, v) {
            (_, Value::Missing) if field.mode == Mode::Optional => self.payload(field, 0, &[]),
            (_, Value::Null) if field.mode != Mode::Required => self.payload(field, 1, &[]),
            (Kind::Text, Value::Text(s)) => self.payload(field, 2, s.as_bytes()),
            (Kind::Bytes, Value::Bytes(s)) => self.payload(field, 2, s),
            (Kind::Bool, Value::Bool(b)) => self.payload(field, 2, &[b as u8]),
            (Kind::U8, Value::U8(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::U16, Value::U16(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::U32, Value::U32(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::U64, Value::U64(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::I8, Value::I8(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::I16, Value::I16(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::I32, Value::I32(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::I64, Value::I64(n)) => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::F32, Value::F32(n)) if n.is_finite() => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::F64, Value::F64(n)) if n.is_finite() => self.payload(field, 2, &n.to_le_bytes()),
            (Kind::F32, Value::F32(_)) | (Kind::F64, Value::F64(_)) => {
                Err(Error::Invalid("non-finite number"))
            }
            _ => Err(Error::SchemaMismatch),
        }
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn payload(&mut self, field: Field, tag: u8, bytes: &[u8]) -> Result<()> {
        let mode = usize::from(field.mode != Mode::Required);
        let var = matches!(field.kind, Kind::Text | Kind::Bytes) && tag == 2;
        if var {
            field.check_value(bytes.len(), self.limits)?;
        }
        let width = if L == crate::layout::FIXED {
            field.slot()?
        } else {
            bytes.len() + if var { 4 } else { 0 }
        };
        let slot = self.window(width.checked_add(mode).ok_or(Error::Capacity)?)?;
        if mode == 1 {
            slot[0] = tag
        }
        if var {
            slot[mode..mode + 4].copy_from_slice(&crate::wire::len32(bytes.len())?);
            slot[mode + 4..mode + 4 + bytes.len()].copy_from_slice(bytes)
        } else if tag == 2 {
            slot[mode..].copy_from_slice(bytes);
        }
        Ok(())
    }
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn window(&mut self, width: usize) -> Result<&mut [u8]> {
        let start = self.cursor;
        let end = start.checked_add(width).ok_or(Error::Capacity)?;
        if end > self.out.len() {
            if L == crate::layout::FIXED {
                return Err(Error::SchemaMismatch);
            }
            grow(self.out, end, self.limits)?;
        }
        self.cursor = end;
        Ok(&mut self.out[start..end])
    }
}

#[cold]
fn grow(buf: &mut Vec<u8>, end: usize, limits: crate::Limits) -> Result<()> {
    limits.frame(end)?;
    let target = buf
        .len()
        .saturating_mul(2)
        .max(end)
        .min(limits.max_frame_bytes);
    buf.try_reserve_exact(target - buf.len())?;
    buf.resize(target, 0);
    Ok(())
}
