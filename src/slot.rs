//! Direct row writes into initialized storage. A failed write is
//! discarded by the public entry point. No partial bytes escape.
use crate::{Error, Field, Kind, Mode, Result, RowWriter, Value};

// Both destinations use one dispatch. A callback per field keeps addresses
// and lengths live in the generated code even for a known primitive type.
trait Destination {
    fn put(&mut self, field: Field, tag: u8, bytes: &[u8]) -> Result<()>;

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn number(&mut self, finite: bool) -> Result<()> {
        if !finite {
            return Err(Error::Invalid("non-finite number"));
        }
        Ok(())
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn plain(&mut self, field: Field, value: Value<'_>) -> Result<()> {
        match (field.kind, value) {
            (_, Value::Missing) if field.mode == Mode::Optional => self.put(field, 0, &[]),
            (_, Value::Null) if field.mode != Mode::Required => self.put(field, 1, &[]),
            (Kind::Text, Value::Text(s)) => self.put(field, 2, s.as_bytes()),
            (Kind::Bytes, Value::Bytes(s)) => self.put(field, 2, s),
            (Kind::Bool, Value::Bool(b)) => self.put(field, 2, &[b as u8]),
            (Kind::U8, Value::U8(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::U16, Value::U16(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::U32, Value::U32(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::U64, Value::U64(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::I8, Value::I8(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::I16, Value::I16(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::I32, Value::I32(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::I64, Value::I64(n)) => self.put(field, 2, &n.to_le_bytes()),
            (Kind::F32, Value::F32(n)) => {
                self.number(n.is_finite())?;
                self.put(field, 2, &n.to_le_bytes())
            }
            (Kind::F64, Value::F64(n)) => {
                self.number(n.is_finite())?;
                self.put(field, 2, &n.to_le_bytes())
            }
            _ => Err(Error::SchemaMismatch),
        }
    }
}

impl<const L: u8> Destination for RowWriter<'_, L> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(&mut self, field: Field, tag: u8, bytes: &[u8]) -> Result<()> {
        self.payload(field, tag, bytes)
    }
}

/// Checked destination for one generated, fixed-width primitive record.
#[doc(hidden)]
pub struct ScalarBlock<'a> {
    bytes: &'a mut [u8],
    cursor: usize,
    invalid_number: bool,
}

impl ScalarBlock<'_> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn cell(&mut self, field: Field, value: Value<'_>) -> Result<()> {
        if field.mode != Mode::Required || field.kind.width().is_none() {
            return Err(Error::SchemaMismatch);
        }
        self.plain(field, value)
    }
}

impl Destination for ScalarBlock<'_> {
    // Required built-ins have no other value error and the entire row fits.
    // Check all float lanes and reject the row before advancing the cursor.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn number(&mut self, finite: bool) -> Result<()> {
        self.invalid_number |= !finite;
        Ok(())
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    fn put(&mut self, _: Field, _: u8, bytes: &[u8]) -> Result<()> {
        let end = self.cursor + bytes.len();
        let slot = self
            .bytes
            .get_mut(self.cursor..end)
            .ok_or(Error::SchemaMismatch)?;
        slot.copy_from_slice(bytes);
        self.cursor = end;
        Ok(())
    }
}

impl<const L: u8> RowWriter<'_, L> {
    // One capacity check for an entire slice of required primitive records.
    // With a short destination we must reach errors in field order. Leave
    // the cursor unchanged and let the ordinary writer perform that walk.
    #[doc(hidden)]
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn try_blocks<'de, R: crate::Record<'de>>(
        &mut self,
        width: usize,
        rows: &[R],
    ) -> Result<bool> {
        if L != crate::layout::GENERAL && L != crate::layout::FIXED {
            return Ok(false);
        }
        if width == 0 {
            return Err(Error::SchemaMismatch);
        }
        let Some(size) = width.checked_mul(rows.len()) else {
            return Ok(false);
        };
        let Some(data) = self.out[self.cursor..].get_mut(..size) else {
            return Ok(false);
        };
        for (row, bytes) in rows.iter().zip(data.chunks_exact_mut(width)) {
            let mut block = ScalarBlock {
                bytes,
                cursor: 0,
                invalid_number: false,
            };
            row.fill_block(&mut block)?;
            if block.invalid_number {
                return Err(Error::Invalid("non-finite number"));
            }
            if block.cursor != width {
                return Err(Error::SchemaMismatch);
            }
        }
        self.cursor += size;
        Ok(true)
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn store(&mut self, field: Field, v: Value<'_>) -> Result<()> {
        #[cfg(feature = "compact")]
        if L == crate::layout::COMPACT && self.compact(field, v)? {
            return Ok(());
        }
        self.plain(field, v)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout::GENERAL, Record, Schema};

    struct Word(Option<Value<'static>>);

    impl<'a> Record<'a> for Word {
        const SCHEMA: Schema = Schema {
            id: 1,
            version: 1,
            fields: &[Field {
                id: 1,
                kind: Kind::U32,
                mode: Mode::Required,
                max_len: 0,
                tag: 0,
            }],
        };

        fn field(&self, _: usize) -> Result<Value<'_>> {
            unreachable!()
        }

        fn read<const L: u8>(_: &mut crate::RowReader<'_, 'a, L>) -> Result<Self> {
            unreachable!()
        }

        fn fill_block(&self, block: &mut ScalarBlock<'_>) -> Result<()> {
            if let Some(value) = self.0 {
                block.cell(Self::SCHEMA.fields[0], value)?;
            }
            Ok(())
        }
    }

    fn word(n: u32) -> Word {
        Word(Some(Value::U32(n)))
    }

    #[test]
    fn only_complete_blocks_advance_past_initialized_bytes() {
        let mut out = vec![0x99; 8];
        let mut writer = RowWriter::<GENERAL> {
            out: &mut out,
            cursor: 3,
            limits: crate::Limits::default(),
        };
        assert!(!writer.try_blocks(6, &[Word(None)]).unwrap());
        for width in [0, 3, 5] {
            assert_eq!(
                writer.try_blocks(width, &[word(5)]),
                Err(Error::SchemaMismatch)
            );
        }
        assert_eq!(
            writer.try_blocks(4, &[Word(Some(Value::I32(5)))]),
            Err(Error::SchemaMismatch)
        );
        assert_eq!(writer.cursor, 3);
        assert!(writer.try_blocks(4, &[word(42)]).unwrap());
        assert_eq!(writer.cursor, 7);
        assert_eq!(&out[3..], &[42, 0, 0, 0, 0x99]);
    }

    #[test]
    fn batch_checks_total_room_and_rejects_an_incomplete_later_row() {
        let mut out = vec![0xdd; 16];
        let mut writer = RowWriter::<GENERAL> {
            out: &mut out,
            cursor: 4,
            limits: crate::Limits::default(),
        };
        let rows = [word(1), Word(None), word(3)];
        for width in [5, usize::MAX] {
            assert!(!writer.try_blocks(width, &rows).unwrap());
        }
        assert_eq!(writer.try_blocks(4, &rows), Err(Error::SchemaMismatch));
        assert_eq!(writer.cursor, 4);
        assert!(writer.try_blocks(4, &[word(1), word(2), word(3)]).unwrap());
        assert_eq!(writer.cursor, 16);
        assert_eq!(&out[4..], &[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);
    }
}
