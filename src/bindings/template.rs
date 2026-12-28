//! Checked General codec for adapters whose schema arrives at runtime.
use super::scan::Scan;
use crate::layout::GENERAL;
use crate::wire::{estimate, len32, minimum_cell, take, word};
use crate::{Error, Field, Kind, Limits, Mode, Result, RowWriter, Schema, Value};

/// A trusted, empty General frame compiled for repeated dynamic writes.
/// Supply a reviewed build artifact, never a peer-selected description.
#[derive(Debug)]
pub struct Template {
    bytes: Vec<u8>,
    fields: Vec<Field>,
    minimum_row: usize,
    estimated_row: usize,
    scan: Scan,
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
            minimum_row: fields.iter().copied().map(minimum_cell::<GENERAL>).sum(),
            estimated_row: crate::wire::general_width(&fields),
            scan: Scan::compile(&fields),
            fields,
        })
    }

    /// The ordered fields expected by the writer.
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    fn body<'a>(&self, mut data: &'a [u8], limits: Limits) -> Result<(usize, &'a [u8])> {
        limits.frame(data.len())?;
        let header = take(&mut data, self.bytes.len())?;
        if header[..16] != self.bytes[..16] || header[24..] != self.bytes[24..] {
            return Err(Error::SchemaMismatch);
        }
        let mut dimensions = &header[16..24];
        let count = word(&mut dimensions)? as usize;
        limits.check(count, self.fields.len())?;
        if word(&mut dimensions)? as usize != data.len() {
            return Err(Error::Invalid("payload length"));
        }
        if data.len() < self.minimum_row.checked_mul(count).ok_or(Error::Capacity)? {
            return Err(Error::Truncated);
        }
        Ok((count, data))
    }

    /// Validate every cell of a General frame and retain an owned, indexed copy.
    /// The index costs four bytes of row storage per row. Applications remain
    /// responsible for authorizing the source and each outgoing selection.
    pub fn prepare_frame(&self, frame: &[u8], limits: Limits) -> Result<crate::PreparedBatch> {
        let mut ends = Vec::new();
        self.check(frame, limits, Some(&mut ends))?;
        let mut owned = Vec::new();
        owned.try_reserve_exact(frame.len())?;
        owned.extend_from_slice(frame);
        Ok(crate::PreparedBatch::new(
            owned,
            self.bytes.len(),
            ends,
            limits,
        ))
    }

    /// Validate and retain the supplied General frame without copying it.
    /// Input capacity, including spare space, stays with the batch. The frame
    /// limit applies to its length. Use [`crate::PreparedBatch::allocated_bytes`]
    /// to charge retained capacity, or [`Self::prepare_frame`] for a fresh copy.
    pub fn prepare_owned_frame(
        &self,
        frame: Vec<u8>,
        limits: Limits,
    ) -> Result<crate::PreparedBatch> {
        let mut ends = Vec::new();
        self.check(&frame, limits, Some(&mut ends))?;
        Ok(crate::PreparedBatch::new(
            frame,
            self.bytes.len(),
            ends,
            limits,
        ))
    }

    /// Check a General frame in place and reuse caller-owned offset storage.
    /// All fields and limits are checked before the view is returned.
    /// Four bytes per row count toward the row storage limit. On failure
    /// `offsets` is empty. Its capacity is retained for the next call.
    ///
    /// The returned view borrows the original frame. Pass only the portion
    /// filled by the upstream reader, excluding unused workspace.
    pub fn index_frame_into<'a>(
        &self,
        frame: &'a [u8],
        offsets: &'a mut Vec<u32>,
        limits: &'a Limits,
    ) -> Result<crate::FrameRows<'a>> {
        offsets.clear();
        if let Err(error) = self.check(frame, *limits, Some(offsets)) {
            offsets.clear();
            return Err(error);
        }
        Ok(crate::FrameRows::checked(
            frame,
            self.bytes.len(),
            offsets,
            limits,
        ))
    }

    /// Validate the entire General frame and return its record count without
    /// allocating decoded rows or offsets. This checks the wire schema and
    /// values. Adapter conversions and application rules require a typed read.
    pub fn validate_frame(&self, frame: &[u8], limits: Limits) -> Result<usize> {
        self.check(frame, limits, None)
    }

    fn check(&self, frame: &[u8], limits: Limits, ends: Option<&mut Vec<u32>>) -> Result<usize> {
        let (count, data) = self.body(frame, limits)?;
        self.scan.validate(data, count, limits, ends)?;
        Ok(count)
    }

    /// Read a General frame matching the trusted template. The callback sees
    /// one reusable row of values whose text and bytes borrow the input.
    /// Stage any effects until this returns success, as later rows can fail.
    pub fn try_decode<'a, E: From<Error>>(
        &self,
        data: &'a [u8],
        limits: Limits,
        mut visit: impl FnMut(&[Value<'a>]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        let (count, mut data) = self.body(data, limits)?;
        let mut values = Vec::new();
        if count > 0 {
            limits.storage::<Value>(self.fields.len())?;
            values
                .try_reserve_exact(self.fields.len())
                .map_err(Error::from)?;
            values.resize(self.fields.len(), Value::Missing);
        }
        for _ in 0..count {
            for (slot, &field) in values.iter_mut().zip(&self.fields) {
                *slot = crate::wire::get::<GENERAL>(&mut data, field, limits)?;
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
        visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.packet(count, out, limits, |_| Ok(()), visit, |_, _, _, ()| Ok(()))
    }

    /// Validate and capture a General batch in one visit per input record.
    /// Row offsets use four bytes of the row storage budget per record.
    pub fn try_prepare<E: From<Error>>(
        &self,
        count: usize,
        limits: Limits,
        visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<crate::PreparedBatch, E> {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        limits.check(count, self.fields.len())?;
        limits.storage::<u32>(count)?;
        ends.try_reserve_exact(count).map_err(Error::from)?;
        self.packet(
            count,
            &mut out,
            limits,
            |_| Ok(()),
            visit,
            |_, _, end, ()| {
                ends.push(u32::try_from(end).map_err(|_| Error::Capacity)?);
                Ok(())
            },
        )?;
        Ok(crate::PreparedBatch::new(
            out,
            self.bytes.len(),
            ends,
            limits,
        ))
    }

    /// Write a complete General snapshot in one pass over the source.
    /// The checkpoint declares the number of rows to visit.
    #[cfg(feature = "delta")]
    pub fn try_encode_snapshot_into<E: From<Error>>(
        &self,
        page: crate::Checkpoint,
        out: &mut Vec<u8>,
        limits: Limits,
        visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.packet(
            page.count,
            out,
            limits,
            |out| {
                limits.frame(20)?;
                out.try_reserve(20)?;
                out.extend_from_slice(&page.snapshot_header());
                Ok(())
            },
            visit,
            |_, _, _, ()| Ok(()),
        )
    }

    /// Write one sparse replacement per visit. The callback writes every
    /// field and returns the original row position in strictly increasing
    /// order. Errors discard the entire message, including the header.
    #[cfg(feature = "delta")]
    pub fn try_encode_changes_into<E: From<Error>>(
        &self,
        base: crate::Checkpoint,
        revision: u64,
        changed: usize,
        out: &mut Vec<u8>,
        limits: Limits,
        visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<usize, E>,
    ) -> std::result::Result<(), E> {
        use crate::delta::PREFIX;
        let mut minimum = 0;
        self.packet(
            changed,
            out,
            limits,
            |out| {
                limits.check(base.count, self.fields.len())?;
                let header = base.delta_header(revision, changed)?;
                let size = changed
                    .checked_mul(4)
                    .and_then(|n| n.checked_add(PREFIX))
                    .ok_or(Error::Capacity)?;
                limits.frame(size)?;
                out.try_reserve(size)?;
                out.extend_from_slice(&header);
                out.resize(size, 0);
                Ok(())
            },
            visit,
            |out, i, _, position| {
                if position < minimum || position >= base.count {
                    return Err(Error::Invalid("delta index"));
                }
                minimum = position + 1;
                let at = PREFIX + i * 4;
                out[at..at + 4].copy_from_slice(&len32(position)?);
                Ok(())
            },
        )
    }

    // Reserve the envelope first. A delta index is filled as soon as its
    // corresponding row has been written and checked in full.
    fn packet<E: From<Error>, T>(
        &self,
        count: usize,
        out: &mut Vec<u8>,
        limits: Limits,
        start: impl FnOnce(&mut Vec<u8>) -> Result<()>,
        mut visit: impl FnMut(usize, &mut Cells<'_, '_>) -> std::result::Result<T, E>,
        mut commit: impl FnMut(&mut [u8], usize, usize, T) -> Result<()>,
    ) -> std::result::Result<(), E> {
        out.clear();
        let result = (|| {
            limits.check(count, self.fields.len())?;
            start(out)?;
            let offset = out.len();
            let payload = offset
                .checked_add(self.bytes.len())
                .ok_or(Error::Capacity)?;
            limits.frame(payload)?;
            let n = len32(count)?;
            let capacity = estimate(payload, count, self.estimated_row, limits);
            out.try_reserve(capacity - offset).map_err(Error::from)?;
            out.extend_from_slice(&self.bytes);
            out[offset + 16..offset + 20].copy_from_slice(&n);
            out.resize(capacity, 0);
            let mut writer = RowWriter::<GENERAL> {
                out,
                cursor: payload,
                limits,
            };
            for i in 0..count {
                let mut cells = Cells {
                    writer: &mut writer,
                    pending: &self.fields,
                    failed: None,
                };
                let extra = visit(i, &mut cells)?;
                if let Some(err) = cells.failed {
                    return Err(err.into());
                }
                if !cells.pending.is_empty() {
                    return Err(Error::SchemaMismatch.into());
                }
                commit(&mut writer.out[..offset], i, writer.cursor - payload, extra)?;
            }
            writer.out.truncate(writer.cursor);
            let size = len32(writer.cursor - payload)?;
            out[offset + 20..offset + 24].copy_from_slice(&size);
            Ok(())
        })();
        if result.is_err() {
            out.clear();
        }
        result
    }
}
