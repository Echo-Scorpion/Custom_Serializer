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
            /// Encode once and retain row boundaries for repeated selections.
            pub fn prepare<'a, R: Record<'a>>(rows: &[R]) -> Result<PreparedBatch> {
                Self::prepare_with_limits(rows, Limits::default())
            }

            /// Charge four bytes per row for offsets in addition to the frame.
            /// The same limits apply to subsequent selections.
            pub fn prepare_with_limits<'a, R: Record<'a>>(
                rows: &[R],
                limits: Limits,
            ) -> Result<PreparedBatch> {
                wire::prepare::<R, { $layout }>(rows, limits)
            }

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

    fn read_at(&self, i: usize) -> Result<R> {
        let view = self.view();
        (self.read)(&self.body[view.offset(i)..view.offset(i + 1)], self.limits)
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

    /// Validate an ordered selection and determine its precise output size
    /// before writing into a caller-owned slice. Repeated positions are valid.
    pub fn select<'s>(&'s self, positions: &'s [usize]) -> Result<RowSelection<'s>> {
        self.view().select(positions)
    }

    /// Copy whole records in caller order, including repeats. Positions are
    /// zero-based. The caller decides which rows the recipient may see.
    /// Invalid positions or resource failures leave the destination empty.
    pub fn copy_selected_into(&self, positions: &[usize], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        self.select(positions)?.append(out)
    }

    /// Copy a selection as a complete snapshot. Assign a new stream
    /// whenever membership, order or authority changes.
    #[cfg(feature = "delta")]
    pub fn copy_snapshot_into(
        &self,
        stream: u64,
        revision: u64,
        positions: &[usize],
        out: &mut Vec<u8>,
    ) -> Result<()> {
        out.clear();
        self.select(positions)?
            .snapshot(stream, revision)?
            .append(out)
    }

    fn view(&self) -> FrameRows<'_> {
        FrameRows {
            header: self.header,
            body: self.body,
            ends: &self.ends,
            limits: self.limits,
        }
    }

    /// Copy the header and a contiguous checked payload without re-encoding cells.
    /// On an invalid range or allocation failure the output is empty.
    pub fn copy_range_into(&self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        self.view().range(range, out)
    }
}

/// An immutable, owned General or Compact frame with row offsets captured
/// during encoding. Rebuild it or apply verified replacements on a source change. Use
/// [`RowIndex`] instead when receiving an existing frame.
pub struct PreparedBatch {
    frame: Vec<u8>,
    start: usize,
    ends: Vec<u32>,
    limits: Limits,
}

impl PreparedBatch {
    pub(crate) fn new(frame: Vec<u8>, start: usize, ends: Vec<u32>, limits: Limits) -> Self {
        Self {
            frame,
            start,
            ends,
            limits,
        }
    }

    /// The ordinary, complete frame. It contains *every* input record.
    pub fn as_bytes(&self) -> &[u8] {
        &self.frame
    }

    /// Create a new batch by replacing whole records at strictly increasing
    /// positions. The patch must have the same schema, layout and limits.
    ///
    /// The caller verifies that positions still identify the same records.
    /// This copies the final bytes and offsets, without decoding the cells.
    /// Both inputs are unchanged even when the new frame exceeds its limit.
    pub fn replaced(&self, positions: &[usize], patch: &Self) -> Result<Self> {
        let base = self.view();
        let changed = patch.view();
        if base.header[4] != changed.header[4] {
            return Err(Error::LayoutMismatch);
        }
        // Only the row count and body length can differ within the header.
        if base.header[..16] != changed.header[..16] || base.header[24..] != changed.header[24..] {
            return Err(Error::SchemaMismatch);
        }
        if base.limits != changed.limits {
            return Err(Error::Invalid("replacement limits"));
        }
        if positions.len() != patch.len() {
            return Err(Error::Invalid("replacement count"));
        }
        let mut retained = base.body.len();
        let mut first = 0;
        for &i in positions {
            if i < first || i >= self.len() {
                return Err(Error::Invalid("replacement position"));
            }
            retained -= base.offset(i + 1) - base.offset(i);
            first = i + 1;
        }
        let size = retained
            .checked_add(changed.body.len())
            .ok_or(Error::Capacity)?;
        let payload = wire::len32(size)?;
        let total = self.start.checked_add(size).ok_or(Error::Capacity)?;
        self.limits.frame(total)?;
        let mut frame = Vec::new();
        let mut ends = Vec::new();
        frame.try_reserve_exact(total)?;
        ends.try_reserve_exact(self.len())?;
        frame.extend_from_slice(base.header);
        frame[20..24].copy_from_slice(&payload);
        first = 0;
        for (j, &i) in positions.iter().enumerate() {
            base.append(first..i, &mut frame, &mut ends);
            changed.append(j..j + 1, &mut frame, &mut ends);
            first = i + 1;
        }
        base.append(first..self.len(), &mut frame, &mut ends);
        Ok(Self::new(frame, self.start, ends, self.limits))
    }

    /// Number of records captured.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether the batch has zero records.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    fn view(&self) -> FrameRows<'_> {
        let (header, body) = self.frame.split_at(self.start);
        FrameRows {
            header,
            body,
            ends: &self.ends,
            limits: self.limits,
        }
    }

    /// Copy one half-open range. Errors leave the destination empty.
    pub fn copy_range_into(&self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        self.view().range(range, out)
    }

    /// Validate an ordered selection and determine its precise output size
    /// before writing into a caller-owned slice. Repeated positions are valid.
    pub fn select<'s>(&'s self, positions: &'s [usize]) -> Result<RowSelection<'s>> {
        self.view().select(positions)
    }

    /// Copy authorized positions in caller order. Repeats are allowed.
    /// Errors leave the destination empty.
    pub fn copy_selected_into(&self, positions: &[usize], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        self.select(positions)?.append(out)
    }

    /// Write a complete snapshot of these positions. Assign a fresh stream
    /// whenever membership, order or authority changes.
    #[cfg(feature = "delta")]
    pub fn copy_snapshot_into(
        &self,
        stream: u64,
        revision: u64,
        positions: &[usize],
        out: &mut Vec<u8>,
    ) -> Result<()> {
        out.clear();
        self.select(positions)?
            .snapshot(stream, revision)?
            .append(out)
    }
}

struct FrameRows<'a> {
    header: &'a [u8],
    body: &'a [u8],
    ends: &'a [u32],
    limits: Limits,
}

impl<'a> FrameRows<'a> {
    // The caller has checked the final byte count, offsets and storage budget.
    fn append(&self, rows: Range<usize>, frame: &mut Vec<u8>, ends: &mut Vec<u32>) {
        if rows.is_empty() {
            return;
        }
        let begin = self.offset(rows.start);
        let written = ends.last().copied().unwrap_or(0);
        frame.extend_from_slice(&self.body[begin..self.offset(rows.end)]);
        let offsets = &self.ends[rows];
        if begin == written as usize {
            ends.extend_from_slice(offsets);
        } else {
            ends.extend(offsets.iter().map(|end| written + (end - begin as u32)));
        }
    }

    fn range(&self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        if range.start > range.end || range.end > self.ends.len() {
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

    fn offset(&self, i: usize) -> usize {
        if i == 0 {
            0
        } else {
            self.ends[i - 1] as usize
        }
    }

    fn select(self, positions: &'a [usize]) -> Result<RowSelection<'a>> {
        let fields = u16::from_le_bytes([self.header[6], self.header[7]]);
        self.limits.check(positions.len(), fields as usize)?;
        let count = wire::len32(positions.len())?;
        let mut size = 0usize;
        for &i in positions {
            let &end = self.ends.get(i).ok_or(Error::Invalid("row position"))?;
            size = size
                .checked_add(end as usize - self.offset(i))
                .ok_or(Error::Capacity)?;
        }
        let payload = wire::len32(size)?;
        let frame_len = self.header.len().checked_add(size).ok_or(Error::Capacity)?;
        self.limits.frame(frame_len)?;
        Ok(RowSelection {
            source: self,
            positions,
            count,
            payload,
            frame_len,
            prefix: None,
        })
    }
}

/// A borrowed selection whose indices, payload size and limits have been checked.
/// Preparing a selection takes one pass over positions and allocates no storage.
pub struct RowSelection<'a> {
    source: FrameRows<'a>,
    positions: &'a [usize],
    count: [u8; 4],
    payload: [u8; 4],
    frame_len: usize,
    prefix: Option<[u8; 20]>,
}

impl RowSelection<'_> {
    /// Attach or replace the complete snapshot header. The limit covers both
    /// the header and the frame. Authority and stream assignment belong to the caller.
    #[cfg(feature = "delta")]
    pub fn snapshot(mut self, stream: u64, revision: u64) -> Result<Self> {
        let page = crate::Checkpoint {
            stream,
            revision,
            count: self.positions.len(),
        };
        let prefix = page.snapshot_header();
        let len = self
            .frame_len
            .checked_add(prefix.len())
            .ok_or(Error::Capacity)?;
        self.source.limits.frame(len)?;
        self.prefix = Some(prefix);
        Ok(self)
    }

    /// Exact encoded length in bytes, including a requested snapshot header.
    pub fn byte_len(&self) -> usize {
        self.frame_len + self.prefix.as_ref().map_or(0, |header| header.len())
    }

    /// Fill the entire slice. A size mismatch leaves the destination untouched.
    pub fn write_exact(&self, out: &mut [u8]) -> Result<()> {
        if out.len() != self.byte_len() {
            return Err(Error::Invalid("selection buffer size"));
        }
        let mut next = 0;
        self.emit(|chunk| {
            let end = next + chunk.len();
            out[next..end].copy_from_slice(chunk);
            next = end;
        });
        Ok(())
    }

    fn append(&self, out: &mut Vec<u8>) -> Result<()> {
        out.try_reserve(self.byte_len())?;
        self.emit(|chunk| out.extend_from_slice(chunk));
        Ok(())
    }

    fn emit(&self, mut write: impl FnMut(&[u8])) {
        if let Some(prefix) = &self.prefix {
            write(prefix);
        }
        let source = &self.source;
        write(&source.header[..16]);
        write(&self.count);
        write(&self.payload);
        write(&source.header[24..]);
        let mut rows = self.positions;
        while let Some((&first, rest)) = rows.split_first() {
            rows = rest;
            let mut stop = first + 1;
            while rows.first() == Some(&stop) {
                stop += 1;
                rows = &rows[1..];
            }
            write(&source.body[source.offset(first)..source.offset(stop)]);
        }
    }
}
