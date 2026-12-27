//! Direct access to one fixed-width record. Decode only the slots requested.
use crate::layout::FIXED;
use crate::{wire, Error, Fixed, Limits, Record, Result, RowReader};
use std::marker::PhantomData;

/// A fixed-width frame with a checked header, schema and total length.
/// Field contents are validated on access. To check every row eagerly, use
/// [`Fixed::decode`] or consume the whole iterator and handle each result.
pub struct FixedIndex<'a, R> {
    body: &'a [u8],
    width: usize,
    limits: Limits,
    record: PhantomData<fn() -> R>,
}

impl Fixed {
    /// Index the frame without allocating a row vector. Each read validates its row.
    pub fn index<'a, R: Record<'a>>(data: &'a [u8]) -> Result<FixedIndex<'a, R>> {
        Self::index_with_limits(data, Limits::default())
    }

    /// Check frame-wide limits at creation and value limits on each read.
    pub fn index_with_limits<'a, R: Record<'a>>(
        mut data: &'a [u8],
        limits: Limits,
    ) -> Result<FixedIndex<'a, R>> {
        limits.frame(data.len())?;
        let width = const { R::SCHEMA.fixed_width() }?;
        let count = wire::parse::<FIXED>(&mut data, R::SCHEMA, R::FIELD_BYTES, limits)?;
        if width.checked_mul(count) != Some(data.len()) {
            return Err(Error::Invalid("fixed payload length"));
        }
        Ok(FixedIndex {
            body: data,
            width,
            limits,
            record: PhantomData,
        })
    }
}

impl<'a, R: Record<'a>> FixedIndex<'a, R> {
    /// Number of slots. Every valid schema has a positive row width.
    pub fn len(&self) -> usize {
        self.body.len() / self.width
    }

    /// Whether the frame contains zero records.
    pub fn is_empty(&self) -> bool {
        self.body.is_empty()
    }

    /// Return a checked row at a zero-based position or `None` outside this batch.
    pub fn get(&self, index: usize) -> Result<Option<R>> {
        if index >= self.len() {
            return Ok(None);
        }
        let start = index * self.width;
        self.read(&self.body[start..start + self.width]).map(Some)
    }

    /// Read slots in either direction. A malformed record does not shift the next one.
    pub fn iter(
        &self,
    ) -> impl ExactSizeIterator<Item = Result<R>> + DoubleEndedIterator + use<'_, 'a, R> {
        self.body
            .chunks_exact(self.width)
            .map(|slot| self.read(slot))
    }

    fn read(&self, mut slot: &'a [u8]) -> Result<R> {
        self.limits.storage::<R>(1)?;
        let mut reader = RowReader::<FIXED> {
            row: &mut slot,
            columns: &mut [],
            present: R::SCHEMA.fields.len(),
            index: 0,
            limits: self.limits,
        };
        let row = R::read(&mut reader)?;
        reader.check_count::<R>()?;
        if !slot.is_empty() {
            return Err(Error::Invalid("trailing bytes"));
        }
        Ok(row)
    }
}
