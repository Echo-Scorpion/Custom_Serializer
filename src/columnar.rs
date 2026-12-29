mod input;
#[cfg(feature = "bindings")]
pub(crate) use input::assemble;
pub use input::{ColumnData, ColumnInput};

use crate::layout::COLUMNAR;
use crate::wire::{get, len32, parse, take, word};
use crate::{Columnar, Error, Field, Limits, Record, Result, Schema, Value};

/// An immutable, validated column stored in a frame.
#[derive(Clone, Copy, Debug)]
pub struct Column<'a> {
    field: Field,
    data: &'a [u8],
    rows: usize,
    limits: Limits,
}

impl<'a> Column<'a> {
    /// Includes per-cell tags and lengths when present.
    pub fn bytes(&self) -> &'a [u8] {
        self.data
    }
    /// The field represented by this column.
    pub fn field(&self) -> Field {
        self.field
    }
    /// Iterate without allocating an owned row. A view checks every column at creation.
    pub fn values(&self) -> impl ExactSizeIterator<Item = Value<'a>> + 'a {
        let mut cursor = self.data;
        let field = self.field;
        let limits = self.limits;
        (0..self.rows).map(move |_| {
            // A Column cannot be constructed externally. Validation uses the same reader
            // and the input slice cannot be mutated during its lifetime.
            get::<COLUMNAR>(&mut cursor, field, limits).expect("validated column")
        })
    }
}

/// A checked index into an immutable columnar frame. Keeps only one slice per field.
#[derive(Debug)]
pub struct Columns<'a> {
    schema: Schema,
    columns: Vec<&'a [u8]>,
    rows: usize,
    limits: Limits,
}
impl<'a> Columns<'a> {
    /// Number of records.
    pub fn len(&self) -> usize {
        self.rows
    }
    /// Whether this batch has zero records.
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }
    /// Get a column by stable field ID.
    pub fn column(&self, id: u16) -> Option<Column<'a>> {
        let i = self
            .schema
            .fields
            .binary_search_by_key(&id, |f| f.id)
            .ok()?;
        Some(Column {
            field: self.schema.fields[i],
            data: self.columns[i],
            rows: self.rows,
            limits: self.limits,
        })
    }
}

impl Columnar {
    /// Validate every cell and borrow the column data without building records.
    pub fn view<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Columns<'a>> {
        Self::view_with_limits::<R>(data, Limits::default())
    }
    /// Validate a borrowed view with explicit limits.
    pub fn view_with_limits<'a, R: Record<'a>>(
        mut data: &'a [u8],
        limits: Limits,
    ) -> Result<Columns<'a>> {
        limits.frame(data.len())?;
        let schema = R::SCHEMA;
        R::VALIDATION?;
        let rows = parse::<COLUMNAR>(&mut data, schema, R::FIELD_BYTES, limits)?;
        let columns = split(data, schema, rows)?;
        for (f, &col) in schema.fields.iter().zip(&columns) {
            validate_column(*f, col, rows, limits)?;
        }
        Ok(Columns {
            schema,
            columns,
            rows,
            limits,
        })
    }
}

pub(crate) fn encode<'a, R: Record<'a>, const L: u8>(
    rows: &[R],
    writer: &mut crate::RowWriter<'_, L>,
) -> Result<()> {
    let fields = R::SCHEMA.fields;
    let start = writer.cursor;
    // Reserve the directory once. Entry zero is always zero.
    writer.window(4 * (fields.len() + 1))?;
    let base = writer.cursor;
    for i in 0..fields.len() {
        R::visit_column(rows, i, writer)?;
        let at = start + 4 * (i + 1);
        let offset = len32(writer.cursor - base)?;
        writer.out[at..at + 4].copy_from_slice(&offset);
    }
    Ok(())
}

// Walk directory entries in order for a batch. The reader keeps the
// resulting slices so each row can resume reading each column.
pub(crate) struct Directory<'a> {
    offsets: &'a [u8],
    data: &'a [u8],
    start: usize,
}

impl<'a> Directory<'a> {
    #[inline]
    pub(crate) fn new(mut data: &'a [u8], fields: usize) -> Result<Self> {
        let mut offsets = take(&mut data, 4 * (fields + 1))?;
        if word(&mut offsets)? != 0 {
            return Err(Error::Invalid("column start"));
        }
        let end = offsets.last_chunk::<4>().ok_or(Error::Truncated)?;
        if u32::from_le_bytes(*end) as usize != data.len() {
            return Err(Error::Invalid("column end"));
        }
        Ok(Self {
            offsets,
            data,
            start: 0,
        })
    }

    #[inline]
    fn next_checked(&mut self, field: Field, count: usize) -> Result<&'a [u8]> {
        let end = word(&mut self.offsets)? as usize;
        let col = self
            .data
            .get(self.start..end)
            .ok_or(Error::Invalid("column offset"))?;
        self.start = end;
        let minimum = crate::wire::minimum_cell::<COLUMNAR>(field)
            .checked_mul(count)
            .ok_or(Error::Capacity)?;
        if col.len() < minimum {
            return Err(Error::Truncated);
        }
        if field.mode == crate::Mode::Required
            && field.kind.width().is_some()
            && col.len() != minimum
        {
            return Err(Error::Invalid("column length"));
        }
        Ok(col)
    }
}

// The outer bounds were checked when the reader was constructed.
// Each pair is checked independently so the offsets never index unchecked data.
#[inline]
pub(crate) fn single_cell(mut data: &[u8], fields: usize, index: usize) -> Result<&[u8]> {
    let offsets = take(&mut data, 4 * (fields + 1))?;
    let mut pair = offsets
        .get(4 * index..)
        .ok_or(Error::Invalid("column offset"))?;
    let start = word(&mut pair)? as usize;
    let end = word(&mut pair)? as usize;
    data.get(start..end).ok_or(Error::Invalid("column offset"))
}

pub(crate) fn split(data: &[u8], schema: Schema, count: usize) -> Result<Vec<&[u8]>> {
    let fields = schema.fields;
    let mut directory = Directory::new(data, fields.len())?;
    let mut out = Vec::with_capacity(fields.len());
    for field in fields {
        out.push(directory.next_checked(*field, count)?);
    }
    Ok(out)
}

pub(crate) fn decode<'a, R: Record<'a>, const REUSE: bool>(
    data: &'a [u8],
    count: usize,
    limits: Limits,
    source: Schema,
    rows: &mut Vec<R>,
) -> Result<()> {
    // Check every column before charging row storage or invoking a reader.
    // Keep up to 16 cursors (256 bytes on a 64-bit target) on the stack.
    let fields = source.fields;
    let mut local = [&[][..]; 16];
    let mut wide;
    let cols = if let Some(slots) = local.get_mut(..fields.len()) {
        let mut directory = Directory::new(data, fields.len())?;
        for (slot, field) in slots.iter_mut().zip(fields) {
            *slot = directory.next_checked(*field, count)?;
        }
        slots
    } else {
        wide = split(data, source, count)?;
        wide.as_mut_slice()
    };
    let mut unused = &[][..];
    let mut reader = crate::RowReader::<COLUMNAR> {
        row: &mut unused,
        columns: cols,
        present: fields.len(),
        limits,
        index: 0,
    };
    reader.fill::<R, REUSE>(rows, count)?;
    if cols.iter().any(|c| !c.is_empty()) {
        return Err(Error::Invalid("column length"));
    }
    Ok(())
}

// Required integer columns have no illegal bit patterns. For those the
// length is the entire validation. Boolean and float payloads still need
// domain checks, even for unrequested columns.
fn validate_column(f: Field, bytes: &[u8], rows: usize, limits: Limits) -> Result<()> {
    use crate::Mode;
    if f.mode == Mode::Required {
        if let Some(width) = f.kind.width() {
            debug_assert_eq!(width.checked_mul(rows), Some(bytes.len()));
            return validate_scalars(f.kind, bytes);
        }
    }
    let mut cursor = bytes;
    for _ in 0..rows {
        get::<COLUMNAR>(&mut cursor, f, limits)?;
    }
    if !cursor.is_empty() {
        return Err(Error::Invalid("column length"));
    }
    Ok(())
}

fn validate_scalars(kind: crate::Kind, bytes: &[u8]) -> Result<()> {
    use crate::Kind;
    let valid = match kind {
        Kind::Bool => bytes.iter().all(|&v| v <= 1),
        Kind::F32 => bytes
            .chunks_exact(4)
            .all(|v| f32::from_le_bytes(v.try_into().unwrap()).is_finite()),
        Kind::F64 => bytes
            .chunks_exact(8)
            .all(|v| f64::from_le_bytes(v.try_into().unwrap()).is_finite()),
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(Error::Invalid("column value"))
    }
}
