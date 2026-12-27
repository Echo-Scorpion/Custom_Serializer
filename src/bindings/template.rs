//! Checked General codec for adapters whose schema arrives at runtime.
use crate::layout::GENERAL;
use crate::wire::{estimate, len32, take, word};
use crate::{Error, Field, Kind, Limits, Mode, Result, RowWriter, Schema, Value};

/// A trusted, empty General frame compiled for repeated dynamic writes.
/// Supply a reviewed build artifact, never a peer-selected description.
#[derive(Debug)]
pub struct Template {
    bytes: Vec<u8>,
    fields: Vec<Field>,
}

/// A single row of a dynamic General frame, visited in field-ID order.
pub struct Cells<'a, 'out> {
    writer: &'a mut RowWriter<'out, GENERAL>,
    pending: &'a [Field],
    failed: Option<Error>,
}

impl Cells<'_, '_> {
    /// Copy one checked value into the frame. Use `Value::Missing` for omissions.
    #[inline]
    pub fn push(&mut self, value: Value<'_>) -> Result<()> {
        if let Some(err) = &self.failed {
            return Err(err.clone());
        }
        let result = if let Some((field, rest)) = self.pending.split_first() {
            self.pending = rest;
            self.writer.cell(*field, value)
        } else {
            Err(Error::SchemaMismatch)
        };
        if let Err(error) = &result {
            self.failed = Some(error.clone());
        }
        result
    }
}

impl Template {
    /// Check and retain an owned copy under the portable schema limits.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut src = bytes;
        if take(&mut src, 6)? != b"CSF1\x01\0" {
            return Err(Error::Invalid("schema template"));
        }
        let count = u16::from_le_bytes(take(&mut src, 2)?.try_into().unwrap()) as usize;
        Limits::portable().check(0, count)?;
        let id = word(&mut src)?;
        let version = word(&mut src)?;
        if word(&mut src)? != 0 || word(&mut src)? != 0 || src.len() != 12 * count {
            return Err(Error::Invalid("schema template"));
        }
        let mut fields = Vec::with_capacity(count);
        for _ in 0..count {
            let descriptor = take(&mut src, 4)?;
            fields.push(Field {
                id: u16::from_le_bytes([descriptor[0], descriptor[1]]),
                kind: match descriptor[2] {
                    1 => Kind::U8,
                    2 => Kind::U16,
                    3 => Kind::U32,
                    4 => Kind::U64,
                    5 => Kind::I8,
                    6 => Kind::I16,
                    7 => Kind::I32,
                    8 => Kind::I64,
                    9 => Kind::F32,
                    10 => Kind::F64,
                    11 => Kind::Bool,
                    12 => Kind::Text,
                    13 => Kind::Bytes,
                    _ => return Err(Error::Invalid("field kind")),
                },
                mode: match descriptor[3] {
                    0 => Mode::Required,
                    1 => Mode::Nullable,
                    2 => Mode::Optional,
                    _ => return Err(Error::Invalid("field mode")),
                },
                max_len: word(&mut src)?,
                tag: word(&mut src)?,
            });
        }
        Schema::check_fields(id, version, &fields)?;
        Ok(Self {
            bytes: bytes.to_vec(),
            fields,
        })
    }

    /// The ordered fields expected by the writer.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// Read a General frame matching the trusted template. The callback sees
    /// one reusable row of values whose text and bytes borrow the input.
    /// Stage any effects until this returns success, as later rows can fail.
    pub fn try_decode<'a, E: From<Error>>(
        &self,
        mut data: &'a [u8],
        limits: Limits,
        mut visit: impl FnMut(&[Value<'a>]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        limits.frame(data.len())?;
        let header = take(&mut data, self.bytes.len())?;
        if header[..16] != self.bytes[..16] || header[24..] != self.bytes[24..] {
            return Err(Error::SchemaMismatch.into());
        }
        let mut dimensions = &header[16..24];
        let count = word(&mut dimensions)? as usize;
        limits.check(count, self.fields.len())?;
        if word(&mut dimensions)? as usize != data.len() {
            return Err(Error::Invalid("payload length").into());
        }
        let mut values = Vec::new();
        if count > 0 {
            limits.storage::<Value>(self.fields.len())?;
            values
                .try_reserve_exact(self.fields.len())
                .map_err(Error::from)?;
        }
        for _ in 0..count {
            values.clear();
            for &field in &self.fields {
                values.push(crate::wire::get::<GENERAL>(&mut data, field, limits)?);
            }
            visit(&values)?;
        }
        if !data.is_empty() {
            return Err(Error::Invalid("trailing bytes").into());
        }
        Ok(())
    }

    /// Write one General frame without materializing intermediate records.
    /// The callback must supply exactly one value for every field in each row.
    /// On a conversion or codec error, the destination is cleared.
    pub fn try_encode_into<E: From<Error>>(
        &self,
        count: usize,
        out: &mut Vec<u8>,
        limits: Limits,
        mut visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        out.clear();
        let result = (|| {
            limits.check(count, self.fields.len())?;
            limits.frame(self.bytes.len())?;
            let n = len32(count)?;
            let capacity = estimate(self.bytes.len(), count, self.fields.len(), limits);
            out.try_reserve(capacity).map_err(Error::from)?;
            out.extend_from_slice(&self.bytes);
            out[16..20].copy_from_slice(&n);
            out.resize(capacity, 0);
            let mut writer = RowWriter::<GENERAL> {
                out,
                cursor: self.bytes.len(),
                limits,
            };
            for i in 0..count {
                let mut cells = Cells {
                    writer: &mut writer,
                    pending: &self.fields,
                    failed: None,
                };
                visit(i, &mut cells)?;
                if let Some(err) = cells.failed {
                    return Err(err.into());
                }
                if !cells.pending.is_empty() {
                    return Err(Error::SchemaMismatch.into());
                }
            }
            writer.out.truncate(writer.cursor);
            let size = len32(writer.cursor - self.bytes.len())?;
            out[20..24].copy_from_slice(&size);
            Ok(())
        })();
        if result.is_err() {
            out.clear();
        }
        result
    }
}
