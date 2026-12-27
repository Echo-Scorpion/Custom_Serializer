use crate::wire::{get, len32, parse, put, take, word};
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
            get::<3>(&mut cursor, field, limits).expect("validated column")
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
        schema.validate()?;
        let rows = parse::<3>(&mut data, schema, limits)?;
        let columns = split(data, schema, rows)?;
        for (f, &col) in schema.fields.iter().zip(&columns) {
            let mut cursor = col;
            for _ in 0..rows {
                get::<3>(&mut cursor, *f, limits)?;
            }
            if !cursor.is_empty() {
                return Err(Error::Invalid("column length"));
            }
        }
        Ok(Columns {
            schema,
            columns,
            rows,
            limits,
        })
    }
}

pub(crate) fn encode<'a, R: Record<'a>>(
    rows: &[R],
    out: &mut Vec<u8>,
    limits: Limits,
) -> Result<()> {
    let fields = R::SCHEMA.fields;
    let start = out.len();
    let base = start + (fields.len() + 1) * 4;
    limits.frame(base)?;
    out.resize(base, 0);
    for (i, field) in fields.iter().enumerate() {
        for row in rows {
            put::<3>(out, *field, row.field(i)?, limits)?;
            limits.frame(out.len())?;
        }
        let at = start + 4 * (i + 1);
        let offset = len32(out.len() - base)?;
        out[at..at + 4].copy_from_slice(&offset);
    }
    Ok(())
}

fn split(mut data: &[u8], schema: Schema, count: usize) -> Result<Vec<&[u8]>> {
    let fields = schema.fields;
    let mut dir = take(&mut data, 4 * (fields.len() + 1))?;
    if word(&mut dir)? != 0 {
        return Err(Error::Invalid("column start"));
    }
    let mut out = Vec::with_capacity(fields.len());
    let mut start = 0;
    for _ in fields {
        let end = word(&mut dir)? as usize;
        let col = data
            .get(start..end)
            .ok_or(Error::Invalid("column offset"))?;
        if col.len() < count {
            return Err(Error::Truncated);
        }
        out.push(col);
        start = end;
    }
    if start != data.len() {
        return Err(Error::Invalid("column end"));
    }
    Ok(out)
}

pub(crate) fn decode<'a, R: Record<'a>>(
    data: &'a [u8],
    count: usize,
    limits: Limits,
) -> Result<Vec<R>> {
    let mut cols = split(data, R::SCHEMA, count)?;
    let mut rows = Vec::new();
    rows.try_reserve_exact(count)?;
    for _ in 0..count {
        let mut fields = R::SCHEMA.fields.iter().zip(cols.iter_mut());
        rows.push(R::read(|| {
            let (f, source) = fields.next().ok_or(Error::SchemaMismatch)?;
            get::<3>(source, *f, limits)
        })?);
        if fields.next().is_some() {
            return Err(Error::SchemaMismatch);
        }
    }
    if cols.iter().any(|c| !c.is_empty()) {
        return Err(Error::Invalid("column length"));
    }
    Ok(rows)
}
