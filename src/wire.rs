use crate::layout::{COLUMNAR, COMPACT, FIXED, GENERAL};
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
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn cell(&mut self, field: Field, value: Value<'_>) -> Result<()> {
        self.store(field, value)
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn len32(len: usize) -> Result<[u8; 4]> {
    Ok(u32::try_from(len)
        .map_err(|_| Error::Capacity)?
        .to_le_bytes())
}

pub(crate) fn header<'a, R: Record<'a>, const L: u8>(count: usize, out: &mut [u8]) -> Result<()> {
    let schema = R::SCHEMA;
    let mut prefix = [0u8; HEADER];
    prefix[..4].copy_from_slice(b"CSF1");
    prefix[4] = L;
    prefix[6..8].copy_from_slice(
        &u16::try_from(schema.fields.len())
            .map_err(|_| Error::Capacity)?
            .to_le_bytes(),
    );
    prefix[8..12].copy_from_slice(&schema.id.to_le_bytes());
    prefix[12..16].copy_from_slice(&schema.version.to_le_bytes());
    prefix[16..20].copy_from_slice(&len32(count)?);
    let (head, descriptors) = out.split_at_mut(HEADER);
    head.copy_from_slice(&prefix);
    if R::FIELD_BYTES.len() == schema.fields.len() {
        descriptors.copy_from_slice(R::FIELD_BYTES.as_flattened());
    } else {
        for (slot, field) in descriptors.chunks_exact_mut(12).zip(schema.fields) {
            slot.copy_from_slice(&field.descriptor());
        }
    }
    Ok(())
}

// Fixed-width General rows have an exact size. For variable rows the
// minimum is known, but a declared maximum can be arbitrarily generous.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RowSize {
    pub(crate) minimum: usize,
    typical: usize,
}

impl RowSize {
    const SAMPLE: usize = 32;

    pub(crate) const fn general(fields: &[Field]) -> Self {
        let mut minimum = 0usize;
        let mut typical = 0usize;
        let mut i = 0;
        while i < fields.len() {
            let field = fields[i];
            let bytes = match field.kind.width() {
                Some(width) => width,
                None => {
                    4 + match field.max_len {
                        1..=12 => field.max_len as usize,
                        _ => 12,
                    }
                }
            };
            let tag = !matches!(field.mode, Mode::Required) as usize;
            minimum += minimum_cell::<GENERAL>(field);
            typical += bytes + tag;
            i += 1;
        }
        Self { minimum, typical }
    }

    // Only sample large batches where tags or variable-length fields
    // account for most of the estimate. Other writers stay single-size.
    #[inline]
    fn adaptive(self, count: usize) -> bool {
        self.typical >= 3 * self.minimum && count >= 2 * Self::SAMPLE
    }

    pub(crate) fn initial(self, start: usize, count: usize, limits: Limits) -> usize {
        if self.adaptive(count) {
            estimate(start, count, self.minimum, limits).max(estimate(
                start,
                Self::SAMPLE,
                self.typical,
                limits,
            ))
        } else {
            estimate(start, count, self.typical, limits)
        }
    }

    #[inline]
    pub(crate) fn sample<const L: u8>(
        self,
        writer: &mut RowWriter<'_, L>,
        start: usize,
        index: usize,
        count: usize,
    ) -> Result<()> {
        if L == GENERAL && index == Self::SAMPLE && self.adaptive(count) {
            self.adjust(
                writer.out,
                start,
                writer.cursor - start,
                count,
                writer.limits,
            )?;
        }
        Ok(())
    }

    // Use the bytes already written. A skewed prefix must not turn a
    // single long label into an unbounded speculative reservation.
    fn adjust(
        self,
        out: &mut Vec<u8>,
        start: usize,
        observed: usize,
        count: usize,
        limits: Limits,
    ) -> Result<()> {
        let extra = observed.saturating_sub(self.minimum * Self::SAMPLE);
        let per_row = self.minimum + extra.div_ceil(Self::SAMPLE);
        let width = (per_row + (per_row - self.minimum) / 16).min(self.typical + self.typical / 2);
        let target = estimate(start, count, width, limits);
        if target > out.len() {
            out.try_reserve_exact(target - out.len())?;
            out.resize(target, 0);
        }
        Ok(())
    }
}

// A short estimate grows on demand and a long one is truncated.
#[inline]
pub(crate) fn estimate(start: usize, count: usize, width: usize, limits: Limits) -> usize {
    start
        .saturating_add(count.saturating_mul(width))
        .min(limits.max_frame_bytes)
}

fn begin<'a, 'out, R: Record<'a>, const L: u8, const N: usize>(
    count: usize,
    out: &'out mut Vec<u8>,
    limits: Limits,
    prefix: &[u8; N],
) -> Result<RowWriter<'out, L>> {
    R::VALIDATION?;
    let fields = R::SCHEMA.fields;
    limits.check(count, fields.len())?;
    let start = N + HEADER + 12 * fields.len();
    limits.frame(start)?;
    let capacity = if L == FIXED {
        let total = const { R::SCHEMA.fixed_width() }?
            .checked_mul(count)
            .and_then(|n| start.checked_add(n))
            .ok_or(Error::Capacity)?;
        limits.frame(total)?;
        total
    } else if L == GENERAL {
        const { RowSize::general(R::SCHEMA.fields) }.initial(start, count, limits)
    } else {
        estimate(start, count, fields.len().saturating_mul(8), limits)
    };
    crate::output::initialize::<L>(out, capacity, limits)?;
    out[..N].copy_from_slice(prefix);
    header::<R, L>(count, &mut out[N..start])?;
    Ok(RowWriter {
        out,
        limits,
        cursor: start,
    })
}

fn finish<const L: u8>(writer: RowWriter<'_, L>, start: usize, offset: usize) -> Result<()> {
    let out = writer.out;
    out.truncate(writer.cursor);
    let len = len32(out.len() - start)?;
    out[offset + 20..offset + HEADER].copy_from_slice(&len);
    Ok(())
}

pub(crate) fn encode<'a, R: Record<'a>, const L: u8, const N: usize>(
    rows: &[R],
    out: &mut Vec<u8>,
    limits: Limits,
    prefix: &[u8; N],
) -> Result<()> {
    let mut writer = begin::<R, L, N>(rows.len(), out, limits, prefix)?;
    let start = writer.cursor;
    #[cfg(feature = "columnar")]
    if L == COLUMNAR {
        crate::columnar::encode(rows, &mut writer)?;
    }
    if L != COLUMNAR && !R::try_visit_slice(rows, &mut writer)? {
        let size = const { RowSize::general(R::SCHEMA.fields) };
        for (i, row) in rows.iter().enumerate() {
            size.sample(&mut writer, start, i, rows.len())?;
            row.visit(&mut writer)?;
        }
    }
    finish(writer, start, N)
}

pub(crate) fn prepare<
    'a,
    R: Record<'a>,
    T: core::borrow::Borrow<R>,
    E: From<Error>,
    const L: u8,
>(
    rows: impl ExactSizeIterator<Item = core::result::Result<T, E>>,
    limits: Limits,
) -> core::result::Result<crate::PreparedBatch, E> {
    let count = rows.len();
    limits.storage::<u32>(count)?;
    let mut out = Vec::new();
    let mut writer = begin::<R, L, 0>(count, &mut out, limits, &[])?;
    let start = writer.cursor;
    let mut ends = Vec::new();
    ends.try_reserve_exact(count).map_err(Error::from)?;
    visit_rows::<R, _, _, L>(rows, count, &mut writer, |cursor| {
        ends.push(u32::try_from(cursor - start).map_err(|_| Error::Capacity)?);
        Ok(())
    })?;
    finish(writer, start, 0)?;
    Ok(crate::PreparedBatch::new(out, start, ends, limits))
}

pub(crate) fn encode_iter<'a, R: Record<'a>, E: From<Error>, const L: u8>(
    rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
    out: &mut Vec<u8>,
    limits: Limits,
) -> core::result::Result<(), E> {
    let count = rows.len();
    let mut writer = begin::<R, L, 0>(count, out, limits, &[])?;
    let start = writer.cursor;
    visit_rows::<R, _, _, L>(rows, count, &mut writer, |_| Ok(()))?;
    finish(writer, start, 0).map_err(E::from)
}

fn visit_rows<'a, R: Record<'a>, T: core::borrow::Borrow<R>, E: From<Error>, const L: u8>(
    mut rows: impl Iterator<Item = core::result::Result<T, E>>,
    count: usize,
    writer: &mut RowWriter<'_, L>,
    mut after: impl FnMut(usize) -> Result<()>,
) -> core::result::Result<(), E> {
    let size = const { RowSize::general(R::SCHEMA.fields) };
    let start = writer.cursor;
    for i in 0..count {
        let row = rows.next().ok_or(Error::Invalid("iterator length"))??;
        size.sample(writer, start, i, count)?;
        row.borrow().visit(writer)?;
        after(writer.cursor)?;
    }
    if rows.next().transpose()?.is_some() {
        return Err(Error::Invalid("iterator length").into());
    }
    Ok(())
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (v, tail) = data.split_at_checked(len).ok_or(Error::Truncated)?;
    *data = tail;
    Ok(v)
}
#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn word(data: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(data, 4)?.try_into().unwrap()))
}

// Checkpoint checks can reject a mismatched count before allocating any
// rows. A matching number still requires validation of the whole frame.
#[cfg(feature = "delta")]
pub(crate) fn declared_count(frame: &[u8]) -> Result<usize> {
    let mut count = frame.get(16..).ok_or(Error::Truncated)?;
    Ok(word(&mut count)? as usize)
}

// The ends cover every byte when N <= len <= 2N. Evaluate both short
// comparisons so the compiler can use fixed-width loads for common labels.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn equal_bytes(a: &[u8], b: &[u8]) -> bool {
    #[inline(always)]
    fn ends<const N: usize>(a: &[u8], b: &[u8]) -> bool {
        let start = a.len() - N;
        (a[..N] == b[..N]) & (a[start..] == b[start..])
    }
    if a.len() != b.len() {
        return false;
    }
    match a.len() {
        0 => true,
        n @ 1..=3 => (a[0] == b[0]) & (a[n / 2] == b[n / 2]) & (a[n - 1] == b[n - 1]),
        4..=7 => ends::<4>(a, b),
        8..=15 => ends::<8>(a, b),
        16..=31 => ends::<16>(a, b),
        32..=64 => ends::<32>(a, b),
        _ => a == b,
    }
}

#[inline]
fn zero_padding(bytes: &[u8]) -> bool {
    if bytes.len() <= 64 {
        equal_bytes(bytes, &[0; 64][..bytes.len()])
    } else {
        bytes.chunks(64).all(|s| s == &[0; 64][..s.len()])
    }
}

#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn get<'a, const L: u8>(
    data: &mut &'a [u8],
    f: Field,
    limits: Limits,
) -> Result<Value<'a>> {
    if L == FIXED {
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
#[inline]
pub(crate) fn absent(data: &mut &[u8], mode: Mode) -> Result<Option<Value<'static>>> {
    match take(data, 1)?[0] {
        0 if mode == Mode::Optional => Ok(Some(Value::Missing)),
        1 => Ok(Some(Value::Null)),
        2 => Ok(None),
        _ => Err(Error::Invalid("presence")),
    }
}

#[inline]
pub(crate) fn variable<'a>(data: &mut &'a [u8], max_len: u32, limits: Limits) -> Result<&'a [u8]> {
    let n = word(data)? as usize;
    limits.field_value(n, max_len)?;
    take(data, n)
}

#[cfg_attr(not(debug_assertions), inline(always))]
fn get_plain<'a, const L: u8>(data: &mut &'a [u8], f: Field, limits: Limits) -> Result<Value<'a>> {
    if f.mode != Mode::Required {
        if let Some(value) = absent(data, f.mode)? {
            return Ok(value);
        }
    }
    #[cfg(feature = "compact")]
    if L == COMPACT {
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
        Kind::F32 => single(take(data, 4)?.try_into().unwrap())?,
        Kind::F64 => double(take(data, 8)?.try_into().unwrap())?,
        Kind::Bool => flag([take(data, 1)?[0]])?,
        Kind::Bytes => Value::Bytes(variable(data, f.max_len, limits)?),
        Kind::Text => Value::Text(
            core::str::from_utf8(variable(data, f.max_len, limits)?)
                .map_err(|_| Error::Invalid("UTF-8"))?,
        ),
    })
}

// The runtime decoder can bind one of these functions for an entire
// homogeneous row. Keep value domains identical to the field-at-a-time path.
#[inline]
pub(crate) fn single(bytes: [u8; 4]) -> Result<Value<'static>> {
    let x = f32::from_le_bytes(bytes);
    if !x.is_finite() {
        return Err(Error::Invalid("non-finite number"));
    }
    Ok(Value::F32(x))
}

#[inline]
pub(crate) fn double(bytes: [u8; 8]) -> Result<Value<'static>> {
    let x = f64::from_le_bytes(bytes);
    if !x.is_finite() {
        return Err(Error::Invalid("non-finite number"));
    }
    Ok(Value::F64(x))
}

#[inline]
pub(crate) fn flag([b]: [u8; 1]) -> Result<Value<'static>> {
    match b {
        0 => Ok(Value::Bool(false)),
        1 => Ok(Value::Bool(true)),
        _ => Err(Error::Invalid("boolean")),
    }
}

// Inlining the header regressed fresh Fixed batches in both studies.
// Share the same checks through one out-of-line call for this layout.
#[cfg_attr(not(debug_assertions), inline(never))]
pub(crate) fn fixed_count(
    data: &mut &[u8],
    schema: Schema,
    cached: &[[u8; 12]],
    limits: Limits,
) -> Result<usize> {
    parse::<FIXED>(data, schema, cached, limits)
}

// In a typed reader the field count and descriptor prefix can be constants.
#[cfg_attr(not(debug_assertions), inline(always))]
pub(crate) fn parse<const L: u8>(
    data: &mut &[u8],
    schema: Schema,
    cached: &[[u8; 12]],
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
    if let Some(prefix) = cached.get(..fields) {
        if take(data, 12 * fields)? != prefix.as_flattened() {
            return Err(Error::SchemaMismatch);
        }
    } else {
        for field in schema.fields {
            if take(data, 12)? != field.descriptor() {
                return Err(Error::SchemaMismatch);
            }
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

// All strict and compatible decoders check the same frame envelope and
// dimensions before constructing any record.
#[inline]
pub(crate) fn payload<'a, R: Record<'a>, const L: u8>(
    mut data: &'a [u8],
    limits: Limits,
    source: Schema,
) -> Result<(usize, &'a [u8])> {
    limits.frame(data.len())?;
    R::VALIDATION?;
    let count = if L == FIXED {
        fixed_count(&mut data, source, R::FIELD_BYTES, limits)?
    } else {
        parse::<L>(&mut data, source, R::FIELD_BYTES, limits)?
    };
    limits.check(count, R::SCHEMA.fields.len())?;
    // Compatible reads may have a shorter descriptor prefix. Exact reads
    // can use a compile-time constant for the width or minimum.
    let full = source.fields.len() == R::SCHEMA.fields.len();
    if L == FIXED {
        let width = if full {
            const { R::SCHEMA.fixed_width() }?
        } else {
            source.fixed_width()?
        };
        if width.checked_mul(count) != Some(data.len()) {
            return Err(Error::Invalid("fixed payload length"));
        }
    }
    if L != FIXED && L != COLUMNAR {
        let minimum = if full {
            const { minimum_row::<L>(R::SCHEMA) }
        } else {
            minimum_row::<L>(source)
        };
        if data.len() < minimum.checked_mul(count).ok_or(Error::Capacity)? {
            return Err(Error::Truncated);
        }
    }
    Ok((count, data))
}

pub(crate) fn decode_one<'a, R: Record<'a>, const L: u8>(
    data: &'a [u8],
    limits: Limits,
) -> Result<R> {
    let (count, data) = payload::<R, L>(data, limits, R::SCHEMA)?;
    if count != 1 {
        return Err(Error::Invalid("expected one record"));
    }
    read_one::<R, L>(data, limits)
}

// The caller checked either the complete frame or the fixed-width slot.
#[inline]
pub(crate) fn read_one<'a, R: Record<'a>, const L: u8>(
    mut data: &'a [u8],
    limits: Limits,
) -> Result<R> {
    limits.storage::<R>(1)?;
    let present = R::SCHEMA.fields.len();
    #[cfg(feature = "columnar")]
    if L == COLUMNAR {
        // Check the outer bounds before reading the first field.
        crate::columnar::Directory::new(data, present)?;
    }
    let mut reader = RowReader::<L> {
        #[cfg(feature = "columnar")]
        columns: &mut [],
        row: &mut data,
        present,
        limits,
        index: 0,
    };
    let row = R::read(&mut reader)?;
    reader.check_count::<R>()?;
    if L != COLUMNAR && !data.is_empty() {
        return Err(Error::Invalid("trailing bytes"));
    }
    Ok(row)
}

pub(crate) fn read_batch<'a, R: Record<'a>, const L: u8, const REUSE: bool>(
    data: &'a [u8],
    limits: Limits,
    source: Schema,
    rows: &mut Vec<R>,
) -> Result<()> {
    let (count, mut data) = payload::<R, L>(data, limits, source)?;
    #[cfg(feature = "columnar")]
    if L == COLUMNAR {
        return crate::columnar::decode::<R, REUSE>(data, count, limits, source, rows);
    }
    let mut reader = RowReader::<L> {
        row: &mut data,
        #[cfg(feature = "columnar")]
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

// A validated schema has at most u16::MAX fields and the minimum
// never exceeds eight bytes per field.
const fn minimum_row<const L: u8>(schema: Schema) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < schema.fields.len() {
        n += minimum_cell::<L>(schema.fields[i]);
        i += 1;
    }
    n
}

/// Smallest legal encoding, including a null or omission tag when allowed.
/// Fixed uses an exact payload length instead.
pub(crate) const fn minimum_cell<const L: u8>(field: Field) -> usize {
    if !matches!(field.mode, Mode::Required) {
        return 1;
    }
    if L == COMPACT && !matches!(field.kind, Kind::F32 | Kind::F64) {
        return 1;
    }
    match field.kind.width() {
        Some(width) => width,
        None => 4,
    }
}

/// Cursor used by generated record implementations. Only the library creates
/// readers, after checking layout, descriptors and compatibility.
#[doc(hidden)]
pub struct RowReader<'r, 'a, const L: u8> {
    pub(crate) row: &'r mut &'a [u8],
    #[cfg(feature = "columnar")]
    pub(crate) columns: &'r mut [&'a [u8]],
    pub(crate) present: usize,
    pub(crate) limits: Limits,
    pub(crate) index: usize,
}
impl<'a, const L: u8> RowReader<'_, 'a, L> {
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn cell(&mut self, field: Field) -> Result<Value<'a>> {
        let i = self.index;
        self.index += 1;
        if i >= self.present {
            return Ok(Value::Missing);
        }
        #[cfg(feature = "columnar")]
        if L == COLUMNAR {
            let direct = self.columns.is_empty();
            let mut one;
            // Batches retain per-column cursors. An exact one-record frame
            // uses adjacent directory offsets to bound each cell directly.
            let cursor = if direct {
                one = crate::columnar::single_cell(self.row, self.present, i)?;
                &mut one
            } else {
                self.columns.get_mut(i).ok_or(Error::SchemaMismatch)?
            };
            let value = get::<COLUMNAR>(cursor, field, self.limits)?;
            if direct && !cursor.is_empty() {
                return Err(Error::Invalid("column length"));
            }
            return Ok(value);
        }
        get::<L>(self.row, field, self.limits)
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn fill<R: Record<'a>, const REUSE: bool>(
        &mut self,
        rows: &mut Vec<R>,
        count: usize,
    ) -> Result<()> {
        self.limits.storage::<R>(count)?;
        if REUSE {
            rows.truncate(count);
        }
        // An inline record can be much larger than its smallest legal wire
        // representation. Grow large records as validation makes progress.
        let large = std::mem::size_of::<R>() > 1024;
        let additional = count - rows.len();
        rows.try_reserve_exact(if large { additional.min(8) } else { additional })?;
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
            if large && rows.len() == rows.capacity() {
                rows.try_reserve_exact(rows.len().min(count - rows.len()))?;
            }
            rows.push(row);
        }
        Ok(())
    }

    #[cfg_attr(not(debug_assertions), inline(always))]
    pub(crate) fn check_count<R: Record<'a>>(&self) -> Result<()> {
        if self.index != R::SCHEMA.fields.len() {
            return Err(Error::SchemaMismatch);
        }
        Ok(())
    }
}
