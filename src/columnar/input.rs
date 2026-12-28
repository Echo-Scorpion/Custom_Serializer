//! Assemble the existing Columnar representation from dense field buffers.

use crate::layout::COLUMNAR;
use crate::wire::{self, len32, HEADER};
use crate::{Columnar, Error, Field, Kind, Limits, Mode, Record, Result};

/// Present values for one field. The schema supplies the field's application
/// tag and limits. Inputs are already in wire units, after any custom adapter.
#[non_exhaustive]
#[derive(Clone, Copy, Debug)]
pub enum ColumnData<'a> {
    U8(&'a [u8]),
    U16(&'a [u16]),
    U32(&'a [u32]),
    U64(&'a [u64]),
    I8(&'a [i8]),
    I16(&'a [i16]),
    I32(&'a [i32]),
    I64(&'a [i64]),
    F32(&'a [f32]),
    F64(&'a [f64]),
    Bool(&'a [bool]),
    Text(&'a [&'a str]),
    Bytes(&'a [&'a [u8]]),
    /// Dense data without tags or padding. Scalars are little-endian
    /// and have no offsets. Text and bytes use concatenated data and
    /// little-endian u32 byte offsets, from zero through the exact end
    /// of the data. Empty values have equal start and end offsets.
    LittleEndian {
        kind: Kind,
        values: &'a [u8],
        offsets: Option<&'a [u8]>,
    },
}

/// One input in increasing field ID order.
#[derive(Clone, Copy, Debug)]
pub struct ColumnInput<'a> {
    id: u16,
    data: ColumnData<'a>,
    tags: Option<&'a [u8]>,
}

impl<'a> ColumnInput<'a> {
    /// Bind a slice of present values to a field.
    pub const fn new(id: u16, data: ColumnData<'a>) -> Self {
        Self {
            id,
            data,
            tags: None,
        }
    }

    /// Supply one tag per row. 0 means missing, 1 means null, 2 consumes
    /// the next dense value. Without tags all rows must have values.
    pub const fn with_tags(mut self, tags: &'a [u8]) -> Self {
        self.tags = Some(tags);
        self
    }

    fn size(self, field: Field, rows: usize, limits: Limits) -> Result<usize> {
        if self.id != field.id {
            return Err(Error::SchemaMismatch);
        }
        let present = if let Some(tags) = self.tags {
            if tags.len() != rows {
                return Err(Error::Invalid("column tags"));
            }
            let mut count = 0;
            for &tag in tags {
                match tag {
                    0 if field.mode == Mode::Optional => {}
                    1 if field.mode != Mode::Required => {}
                    2 => count += 1,
                    _ => return Err(Error::Invalid("presence")),
                }
            }
            count
        } else {
            rows
        };

        let check_count = |kind, n| {
            if field.kind != kind || n != present {
                Err(Error::SchemaMismatch)
            } else {
                Ok(())
            }
        };
        let scalar = |kind: Kind, n: usize| {
            check_count(kind, n)?;
            n.checked_mul(kind.width().ok_or(Error::SchemaMismatch)?)
                .ok_or(Error::Capacity)
        };
        let size = match self.data {
            ColumnData::LittleEndian {
                kind,
                values,
                offsets,
            } => {
                if field.kind != kind {
                    return Err(Error::SchemaMismatch);
                }
                packed_size(field, present, values, offsets, limits)?
            }
            ColumnData::U8(xs) => scalar(Kind::U8, xs.len())?,
            ColumnData::U16(xs) => scalar(Kind::U16, xs.len())?,
            ColumnData::U32(xs) => scalar(Kind::U32, xs.len())?,
            ColumnData::U64(xs) => scalar(Kind::U64, xs.len())?,
            ColumnData::I8(xs) => scalar(Kind::I8, xs.len())?,
            ColumnData::I16(xs) => scalar(Kind::I16, xs.len())?,
            ColumnData::I32(xs) => scalar(Kind::I32, xs.len())?,
            ColumnData::I64(xs) => scalar(Kind::I64, xs.len())?,
            ColumnData::F32(xs) => {
                let size = scalar(Kind::F32, xs.len())?;
                if !xs.iter().all(|v| v.is_finite()) {
                    return Err(Error::Invalid("column value"));
                }
                size
            }
            ColumnData::F64(xs) => {
                let size = scalar(Kind::F64, xs.len())?;
                if !xs.iter().all(|v| v.is_finite()) {
                    return Err(Error::Invalid("column value"));
                }
                size
            }
            ColumnData::Bool(xs) => scalar(Kind::Bool, xs.len())?,
            ColumnData::Text(xs) => {
                check_count(Kind::Text, xs.len())?;
                variable_size(xs.iter().map(|v| v.len()), field, limits)?
            }
            ColumnData::Bytes(xs) => {
                check_count(Kind::Bytes, xs.len())?;
                variable_size(xs.iter().map(|v| v.len()), field, limits)?
            }
        };
        size.checked_add(if field.mode == Mode::Required {
            0
        } else {
            rows
        })
        .ok_or(Error::Capacity)
    }

    // The prepass establishes every cardinality and bounds each copy.
    fn fill(self, field: Field, rows: usize, out: &mut [u8]) -> usize {
        let dst = Destination {
            out,
            rows,
            tagged: field.mode != Mode::Required,
            tags: self.tags,
        };
        match self.data {
            ColumnData::U8(xs) => dst.scalar(xs, u8::to_le_bytes),
            ColumnData::U16(xs) => dst.scalar(xs, u16::to_le_bytes),
            ColumnData::U32(xs) => dst.scalar(xs, u32::to_le_bytes),
            ColumnData::U64(xs) => dst.scalar(xs, u64::to_le_bytes),
            ColumnData::I8(xs) => dst.scalar(xs, i8::to_le_bytes),
            ColumnData::I16(xs) => dst.scalar(xs, i16::to_le_bytes),
            ColumnData::I32(xs) => dst.scalar(xs, i32::to_le_bytes),
            ColumnData::I64(xs) => dst.scalar(xs, i64::to_le_bytes),
            ColumnData::F32(xs) => dst.scalar(xs, f32::to_le_bytes),
            ColumnData::F64(xs) => dst.scalar(xs, f64::to_le_bytes),
            ColumnData::Bool(xs) => dst.scalar(xs, |b| [u8::from(b)]),
            ColumnData::LittleEndian {
                values,
                offsets: None,
                kind,
            } => {
                if !dst.tagged {
                    dst.out[..values.len()].copy_from_slice(values);
                    return values.len();
                }
                dst.write(
                    values.chunks_exact(kind.width().expect("validated scalar")),
                    false,
                )
            }
            ColumnData::LittleEndian {
                values,
                offsets: Some(offsets),
                ..
            } => {
                let mut start = 0;
                dst.write(
                    ends(offsets).map(|end| {
                        let value = &values[start..end];
                        start = end;
                        value
                    }),
                    true,
                )
            }
            ColumnData::Text(xs) => dst.write(xs.iter().map(|s| s.as_bytes()), true),
            ColumnData::Bytes(xs) => dst.write(xs.iter(), true),
        }
    }
}

fn ends(offsets: &[u8]) -> impl Iterator<Item = usize> + '_ {
    offsets[4..]
        .chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
}

fn packed_size(
    field: Field,
    present: usize,
    values: &[u8],
    offsets: Option<&[u8]>,
    limits: Limits,
) -> Result<usize> {
    limits.frame(values.len())?;
    if let Some(width) = field.kind.width() {
        if offsets.is_some() || present.checked_mul(width) != Some(values.len()) {
            return Err(Error::Invalid("scalar column length"));
        }
        super::validate_scalars(field.kind, values)?;
        return Ok(values.len());
    }
    // One leading zero and one exclusive end per present value. Even
    // a column with no values needs the leading zero.
    let offsets = offsets.ok_or(Error::Invalid("column offsets"))?;
    let prefixes = present.checked_mul(4).ok_or(Error::Capacity)?;
    if prefixes.checked_add(4) != Some(offsets.len()) || offsets[..4] != [0; 4] {
        return Err(Error::Invalid("column offsets"));
    }
    let total = prefixes.checked_add(values.len()).ok_or(Error::Capacity)?;
    limits.frame(total)?;
    len32(values.len())?;
    let text = if field.kind == Kind::Text {
        Some(std::str::from_utf8(values).map_err(|_| Error::Invalid("UTF-8"))?)
    } else {
        None
    };
    let mut start = 0;
    for end in ends(offsets) {
        if end < start || end > values.len() || text.is_some_and(|s| !s.is_char_boundary(end)) {
            return Err(Error::Invalid("column offset"));
        }
        limits.field_value(end - start, field.max_len)?;
        start = end;
    }
    if start != values.len() {
        return Err(Error::Invalid("column end"));
    }
    Ok(total)
}

fn variable_size(
    lengths: impl Iterator<Item = usize>,
    field: Field,
    limits: Limits,
) -> Result<usize> {
    let mut total = 0usize;
    for len in lengths {
        limits.field_value(len, field.max_len)?;
        len32(len)?;
        total = total
            .checked_add(4)
            .and_then(|n| n.checked_add(len))
            .ok_or(Error::Capacity)?;
    }
    Ok(total)
}

struct Destination<'a> {
    out: &'a mut [u8],
    rows: usize,
    tagged: bool,
    tags: Option<&'a [u8]>,
}

impl Destination<'_> {
    fn scalar<const N: usize, T: Copy>(self, values: &[T], encode: impl Fn(T) -> [u8; N]) -> usize {
        if self.tagged {
            return self.write(values.iter().copied().map(encode), false);
        }
        // No tags or invalid bit patterns remain. Keep this loop contiguous
        // so the compiler can turn a little-endian copy into one bulk move.
        let len = values.len() * N;
        for (slot, &value) in self.out[..len].chunks_exact_mut(N).zip(values) {
            slot.copy_from_slice(&encode(value));
        }
        len
    }

    fn write<T: AsRef<[u8]>>(self, mut values: impl Iterator<Item = T>, variable: bool) -> usize {
        let mut pos = 0;
        for row in 0..self.rows {
            if self.tagged {
                let tag = self.tags.map_or(2, |tags| tags[row]);
                self.out[pos] = tag;
                pos += 1;
                if tag != 2 {
                    continue;
                }
            }
            let value = values.next().expect("checked present count");
            let bytes = value.as_ref();
            if variable {
                self.out[pos..pos + 4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
                pos += 4;
            }
            self.out[pos..pos + bytes.len()].copy_from_slice(bytes);
            pos += bytes.len();
        }
        debug_assert!(values.next().is_none());
        pos
    }
}

impl Columnar {
    /// Encode an entire batch from columns using the record's schema.
    pub fn encode_columns<'a, R: Record<'a>>(
        rows: usize,
        columns: &[ColumnInput<'_>],
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        Self::encode_columns_into::<R>(rows, columns, &mut out)?;
        Ok(out)
    }

    /// Reuse a destination. Any error leaves it empty.
    pub fn encode_columns_into<'a, R: Record<'a>>(
        rows: usize,
        columns: &[ColumnInput<'_>],
        out: &mut Vec<u8>,
    ) -> Result<()> {
        Self::encode_columns_into_with_limits::<R>(rows, columns, out, Limits::default())
    }

    /// Check the full set of columns under explicit limits and replace the
    /// destination. The encoder never constructs a row or calls its adapters.
    pub fn encode_columns_into_with_limits<'a, R: Record<'a>>(
        rows: usize,
        columns: &[ColumnInput<'_>],
        out: &mut Vec<u8>,
        limits: Limits,
    ) -> Result<()> {
        crate::output::replace(out, |out| {
            R::VALIDATION?;
            assemble(R::SCHEMA.fields, rows, columns, out, limits, |prefix| {
                wire::header::<R, COLUMNAR>(rows, prefix)
            })
        })
    }
}

pub(crate) fn assemble(
    fields: &[Field],
    rows: usize,
    columns: &[ColumnInput<'_>],
    out: &mut Vec<u8>,
    limits: Limits,
    header: impl FnOnce(&mut [u8]) -> Result<()>,
) -> Result<()> {
    limits.check(rows, fields.len())?;
    if fields.len() != columns.len() {
        return Err(Error::SchemaMismatch);
    }
    // Both schemas and templates have a u16 field count. Check lengths
    // before growing storage, including when the caller raises the limits.
    len32(rows)?;
    let begin = HEADER + 12 * fields.len();
    let directory = 4 * (fields.len() + 1);
    let mut len = begin + directory;
    limits.frame(len)?;
    for (&f, &input) in fields.iter().zip(columns) {
        len = len
            .checked_add(input.size(f, rows, limits)?)
            .ok_or(Error::Capacity)?;
        limits.frame(len)?;
    }
    let payload = len32(len - begin)?;
    if out.len() < len {
        out.try_reserve_exact(len - out.len())?;
    }
    out.resize(len, 0);
    let (prefix, body) = out.split_at_mut(begin);
    header(prefix)?;
    prefix[20..24].copy_from_slice(&payload);
    let (index, data) = body.split_at_mut(directory);
    index[..4].fill(0);
    let mut pos = 0;
    for ((slot, &input), &field) in index[4..].chunks_exact_mut(4).zip(columns).zip(fields) {
        pos += input.fill(field, rows, &mut data[pos..]);
        slot.copy_from_slice(&len32(pos)?);
    }
    debug_assert_eq!(pos, data.len());
    Ok(())
}
