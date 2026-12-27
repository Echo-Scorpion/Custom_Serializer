//! Eager validation and compact offsets for variable-width row frames.
use super::Rows;
use crate::{wire, Error, General, Limits, Record, Result};
use std::ops::Range;

/// A fully checked General or Compact frame with one 32-bit end offset per row.
///
/// Creating the index decodes and discards every row once. A subsequent lookup
/// decodes just the requested row. Copying a range preserves its wire bytes.
/// The index borrows the original frame and never retains decoded records.
pub struct RowIndex<'a, R> {
    header: &'a [u8],
    body: &'a [u8],
    ends: Vec<u32>,
    limits: Limits,
    read: fn(&'a [u8], Limits) -> Result<R>,
}

macro_rules! indexed {
    ($name:ty, $layout:expr) => {
        impl $name {
            /// Validate every row and retain a bounded table of offsets.
            pub fn index<'a, R: Record<'a>>(frame: &'a [u8]) -> Result<RowIndex<'a, R>> {
                Self::index_with_limits(frame, Limits::default())
            }

            /// Charge one transient record and four bytes per row to the
            /// row storage limit. Child allocations of owned fields are separate.
            pub fn index_with_limits<'a, R: Record<'a>>(
                frame: &'a [u8],
                limits: Limits,
            ) -> Result<RowIndex<'a, R>> {
                RowIndex::open::<{ $layout }>(frame, limits)
            }
        }
    };
}
indexed!(General, crate::layout::GENERAL);
#[cfg(feature = "compact")]
indexed!(crate::Compact, crate::layout::COMPACT);

impl<'a, R: Record<'a>> RowIndex<'a, R> {
    fn open<const L: u8>(frame: &'a [u8], limits: Limits) -> Result<Self> {
        let mut scan = Rows::<R>::open::<L>(frame, limits)?;
        let count = scan.left;
        let available = if count == 0 {
            limits.max_row_storage
        } else {
            limits
                .max_row_storage
                .checked_sub(std::mem::size_of::<R>())
                .ok_or(Error::Limit("row storage"))?
        };
        if count > available / std::mem::size_of::<u32>() {
            return Err(Error::Limit("row storage"));
        }
        let body = scan.data;
        let header = &frame[..frame.len() - body.len()];
        let mut ends = Vec::new();
        ends.try_reserve_exact(count)?;
        while let Some(record) = scan.next() {
            drop(record?);
            // The enclosing payload length was already checked as a u32.
            ends.push(u32::try_from(body.len() - scan.data.len()).map_err(|_| Error::Capacity)?);
        }
        Ok(Self {
            header,
            body,
            ends,
            limits,
            read: wire::read_one::<R, L>,
        })
    }

    /// Number of validated records in the frame.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether the frame contains no records.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    fn offset(&self, i: usize) -> usize {
        if i == 0 {
            0
        } else {
            self.ends[i - 1] as usize
        }
    }

    fn read_at(&self, i: usize) -> Result<R> {
        (self.read)(&self.body[self.offset(i)..self.offset(i + 1)], self.limits)
    }

    /// Read one record by zero-based position. Out-of-range positions yield
    /// None. Fallible record adapters may still fail on a second read.
    pub fn get(&self, i: usize) -> Result<Option<R>> {
        if i >= self.len() {
            return Ok(None);
        }
        self.read_at(i).map(Some)
    }

    /// Read the indexed rows in either direction, with constant-time nth access.
    pub fn iter(
        &self,
    ) -> impl DoubleEndedIterator<Item = Result<R>> + ExactSizeIterator + use<'_, 'a, R> {
        (0..self.len()).map(|i| self.read_at(i))
    }

    /// Return a stand-alone frame containing the indicated half-open range.
    /// An in-range empty selection produces a zero-row frame.
    pub fn copy_range(&self, range: Range<usize>) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.copy_range_into(range, &mut out)?;
        Ok(out)
    }

    /// Copy the header and a contiguous checked payload without re-encoding cells.
    /// On an invalid range or allocation failure the output is empty.
    pub fn copy_range_into(&self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        if range.start > range.end || range.end > self.len() {
            return Err(Error::Invalid("row range"));
        }
        let bytes = &self.body[self.offset(range.start)..self.offset(range.end)];
        let count = wire::len32(range.len())?;
        let len = wire::len32(bytes.len())?;
        // This is at most the size of the already-checked source frame.
        out.try_reserve(self.header.len() + bytes.len())?;
        out.extend_from_slice(self.header);
        out[16..20].copy_from_slice(&count);
        out[20..24].copy_from_slice(&len);
        out.extend_from_slice(bytes);
        Ok(())
    }
}
