//! Eager validation and compact offsets for variable-width row frames.
use super::Rows;
use crate::{wire, Error, General, Limits, Record, Result};
use std::ops::Range;

mod directory;
pub use directory::RowDirectory;

fn row_offset(ends: &[u32], i: usize) -> usize {
    if i == 0 {
        0
    } else {
        ends[i - 1] as usize
    }
}

fn row_span(ends: &[u32], rows: &Range<usize>) -> Result<Range<usize>> {
    if rows.start > rows.end || rows.end > ends.len() {
        return Err(Error::Invalid("row range"));
    }
    Ok(row_offset(ends, rows.start)..row_offset(ends, rows.end))
}

fn append_header(
    out: &mut Vec<u8>,
    source: &[u8],
    count: [u8; 4],
    payload: [u8; 4],
    prefix: Option<&[u8; 20]>,
) {
    if let Some(prefix) = prefix {
        out.extend_from_slice(prefix);
    }
    let header = out.len();
    out.extend_from_slice(source);
    out[header + 16..header + 20].copy_from_slice(&count);
    out[header + 20..header + 24].copy_from_slice(&payload);
}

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
                wire::prepare::<R, _, _, { $layout }>(rows.iter().map(Ok), limits)
            }

            /// Capture an exact-size projection without a temporary row vector.
            pub fn prepare_iter<'a, R: Record<'a>>(
                rows: impl ExactSizeIterator<Item = R>,
            ) -> Result<PreparedBatch> {
                Self::prepare_iter_with_limits(rows, Limits::default())
            }

            /// Capture projected records and charge four bytes per row for offsets.
            pub fn prepare_iter_with_limits<'a, R: Record<'a>>(
                rows: impl ExactSizeIterator<Item = R>,
                limits: Limits,
            ) -> Result<PreparedBatch> {
                Self::try_prepare_iter_with_limits(rows.map(Ok), limits)
            }

            /// Keep domain errors from a fallible projection. No partial batch
            /// escapes on failure or an incorrect iterator length.
            pub fn try_prepare_iter<'a, R: Record<'a>, E: From<Error>>(
                rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
            ) -> core::result::Result<PreparedBatch, E> {
                Self::try_prepare_iter_with_limits(rows, Limits::default())
            }

            /// Apply the same frame, dimension, value and offset limits as
            /// [`Self::prepare_with_limits`]. Stop at the first failed record.
            pub fn try_prepare_iter_with_limits<'a, R: Record<'a>, E: From<Error>>(
                rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
                limits: Limits,
            ) -> core::result::Result<PreparedBatch, E> {
                wire::prepare::<R, _, _, { $layout }>(rows, limits)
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

// The index and a transient record share the row storage allowance.
fn check_index_storage<R>(count: usize, limits: Limits) -> Result<()> {
    if count != 0 {
        let available = limits
            .max_row_storage
            .checked_sub(std::mem::size_of::<R>())
            .ok_or(Error::Limit("row storage"))?;
        if count > available / std::mem::size_of::<u32>() {
            return Err(Error::Limit("row storage"));
        }
    }
    Ok(())
}

impl<'a, R: Record<'a>> RowIndex<'a, R> {
    fn open<const L: u8>(frame: &'a [u8], limits: Limits) -> Result<Self> {
        let mut scan = Rows::<R>::open::<L>(frame, limits)?;
        let count = scan.left;
        check_index_storage::<R>(count, limits)?;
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
        super::indexed(self.len(), |i| self.read_at(i))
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

    /// Prepare a checked half-open range in constant time, with no positions
    /// array. A nonempty range produces exactly one borrowed row segment.
    pub fn select_range(&self, rows: Range<usize>) -> Result<RowSelection<'_>> {
        self.view().select_range(rows)
    }

    /// Copy whole records in caller order, including repeats. Positions are
    /// zero-based. The caller decides which rows the recipient may see.
    /// Invalid positions or resource failures leave the destination empty.
    pub fn copy_selected_into(&self, positions: &[usize], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        self.select(positions)?.write_into(out)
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
            .write_into(out)
    }

    /// Borrow the validated rows for code shared with other indexed sources.
    pub fn view(&self) -> FrameRows<'_> {
        FrameRows {
            header: self.header,
            body: self.body,
            ends: &self.ends,
            limits: &self.limits,
        }
    }

    /// Copy the header and a contiguous checked payload without re-encoding cells.
    /// On an invalid range or allocation failure the output is empty.
    pub fn copy_range_into(&self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        self.view().range(range, out)
    }
}

/// An owned General or Compact frame with row offsets captured
/// during encoding. Rebuild it or apply verified replacements on a source change. Use
/// [`RowIndex`] instead when receiving an existing frame.
pub struct PreparedBatch {
    frame: Vec<u8>,
    start: usize,
    ends: Vec<u32>,
    limits: Limits,
}

struct PatchPlan {
    total: usize,
    payload: [u8; 4],
    same_widths: bool,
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

    /// Heap capacity of the frame and offset buffers, including unused space.
    /// Excludes this value itself, allocator overhead and external indices.
    pub fn allocated_bytes(&self) -> usize {
        self.frame
            .capacity()
            .saturating_add(self.ends.capacity() * std::mem::size_of::<u32>())
    }

    /// Read the stored records as a matching Rust type. This checks the
    /// descriptors and charges one transient record in addition to the
    /// offsets. Field conversions run only on visited rows and can fail.
    /// Borrowed fields point into this batch. Both directions and skipping
    /// to a position use the existing index.
    pub fn records<'a, R: Record<'a>>(
        &'a self,
    ) -> Result<impl ExactSizeIterator<Item = Result<R>> + DoubleEndedIterator + use<'a, R>> {
        let read = self.reader::<R>()?;
        Ok(super::indexed(self.len(), read))
    }

    // Only call the returned reader with a checked index into this batch.
    pub(crate) fn reader<'a, R: Record<'a>>(
        &'a self,
    ) -> Result<impl Fn(usize) -> Result<R> + use<'a, R>> {
        #[cfg(feature = "compact")]
        use crate::layout::COMPACT;
        use crate::layout::GENERAL;

        let decode: fn(&'a [u8], Limits) -> Result<R> = match self.frame[4] {
            GENERAL => {
                wire::payload::<R, GENERAL>(&self.frame, self.limits, R::SCHEMA)?;
                wire::read_one::<R, GENERAL>
            }
            #[cfg(feature = "compact")]
            COMPACT => {
                wire::payload::<R, COMPACT>(&self.frame, self.limits, R::SCHEMA)?;
                wire::read_one::<R, COMPACT>
            }
            _ => return Err(Error::LayoutMismatch),
        };
        check_index_storage::<R>(self.len(), self.limits)?;
        let view = self.view();
        Ok(move |i| decode(&view.body[view.offset(i)..view.offset(i + 1)], *view.limits))
    }

    /// Create a new batch by replacing whole records at strictly increasing
    /// positions. The patch must have the same schema, layout and limits.
    ///
    /// The caller verifies that positions still identify the same records.
    /// This copies the final bytes and offsets, without decoding the cells.
    /// Both inputs are unchanged even when the new frame exceeds its limit.
    pub fn replaced(&self, positions: &[usize], patch: &Self) -> Result<Self> {
        let plan = self.check_patch(positions.iter().copied(), patch)?;
        self.copy_with_patch(positions, patch, plan)
    }

    /// Replace whole records in an exclusively owned batch. Apply the same
    /// schema, order and limit checks as [`Self::replaced`] before writing.
    /// The caller must establish that positions still denote the same records.
    ///
    /// If each replacement keeps its original byte length, only those bytes
    /// change. Otherwise move the intervening rows inside the same buffer.
    /// Only growth beyond the current capacity can allocate. An error leaves
    /// the batch unchanged.
    pub fn replace_in_place(&mut self, positions: &[usize], patch: &Self) -> Result<()> {
        self.replace_with_prefix(positions.len(), |i| positions[i], patch, 0)
    }

    // Both callers borrow an immutable index for this entire operation.
    // Keep the lookup internal so the positions used for the moves are
    // guaranteed to be the same ones checked before any write.
    pub(crate) fn replace_with_prefix(
        &mut self,
        count: usize,
        position: impl Fn(usize) -> usize + Copy,
        patch: &Self,
        prefix: usize,
    ) -> Result<()> {
        let positions = (0..count).map(position);
        let plan = self.check_patch(positions.clone(), patch)?;
        self.limits
            .frame(plan.total.checked_add(prefix).ok_or(Error::Capacity)?)?;
        // Complete the only fallible allocation before touching any byte.
        if plan.total > self.frame.len() {
            self.frame
                .try_reserve_exact(plan.total - self.frame.len())?;
        }
        if positions.len() == self.len() {
            self.frame.clear();
            self.frame.extend_from_slice(&patch.frame);
            self.ends.copy_from_slice(&patch.ends);
        } else if plan.same_widths {
            self.overwrite(positions, patch);
        } else {
            self.relocate(position, patch, plan);
        }
        Ok(())
    }

    fn check_patch(
        &self,
        positions: impl ExactSizeIterator<Item = usize>,
        patch: &Self,
    ) -> Result<PatchPlan> {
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
        if positions.len() == self.len() {
            if !positions.eq(0..self.len()) {
                return Err(Error::Invalid("replacement position"));
            }
            return Ok(PatchPlan {
                total: patch.frame.len(),
                payload: wire::len32(changed.body.len())?,
                same_widths: false,
            });
        }
        let mut retained = base.body.len();
        let mut first = 0;
        let mut same_widths = true;
        let mut previous = 0;
        for (i, &end) in positions.zip(&patch.ends) {
            if i < first || i >= self.len() {
                return Err(Error::Invalid("replacement position"));
            }
            let old = base.offset(i + 1) - base.offset(i);
            retained -= old;
            same_widths &= old == (end - previous) as usize;
            previous = end;
            first = i + 1;
        }
        let size = retained
            .checked_add(changed.body.len())
            .ok_or(Error::Capacity)?;
        let payload = wire::len32(size)?;
        let total = self.start.checked_add(size).ok_or(Error::Capacity)?;
        self.limits.frame(total)?;
        Ok(PatchPlan {
            total,
            payload,
            same_widths,
        })
    }

    // Called only after verifying each row width separately. Equal aggregate
    // size alone does not establish the boundaries of the changed records.
    fn overwrite(&mut self, positions: impl Iterator<Item = usize>, patch: &Self) {
        let mut offset = 0;
        let input = &patch.frame[patch.start..];
        let output = &mut self.frame[self.start..];
        for (i, &end) in positions.zip(&patch.ends) {
            let end = end as usize;
            let stop = self.ends[i] as usize;
            let start = stop - (end - offset);
            output[start..stop].copy_from_slice(&input[offset..end]);
            offset = end;
        }
    }

    // Each unmodified run after an edit moves by the cumulative change in
    // length up to that edit. Do all leftward moves from the front, then all
    // rightward moves from the back. These passes cannot clobber an unread
    // run. Runs stay ordered, and a run that moves in the opposite direction
    // has its source entirely outside this run's destination. Keep the old
    // offsets until both passes finish, then fill the gaps from the patch.
    fn relocate(
        &mut self,
        position: impl Fn(usize) -> usize + Copy,
        patch: &Self,
        plan: PatchPlan,
    ) {
        let count = self.len();
        let next = |j: usize| {
            if j + 1 < patch.len() {
                position(j + 1)
            } else {
                count
            }
        };
        if plan.total > self.frame.len() {
            self.frame.resize(plan.total, 0);
        }
        let body = &mut self.frame[self.start..];
        let at = |i: usize| if i == 0 { 0 } else { self.ends[i - 1] as usize };
        let run = |j: usize| {
            let i = position(j);
            let start = at(i + 1);
            (start..at(next(j)), start - at(i))
        };
        let mut removed = 0;
        for (j, &end) in patch.ends.iter().enumerate() {
            let (span, width) = run(j);
            removed += width;
            let inserted = end as usize;
            if inserted < removed && !span.is_empty() {
                let dest = span.start - (removed - inserted);
                body.copy_within(span, dest);
            }
        }
        for (j, &end) in patch.ends.iter().enumerate().rev() {
            let (span, width) = run(j);
            let inserted = end as usize;
            if inserted > removed && !span.is_empty() {
                let dest = span.start + (inserted - removed);
                body.copy_within(span, dest);
            }
            removed -= width;
        }

        let input = &patch.frame[patch.start..];
        let mut begin = 0;
        for (j, i) in (0..patch.len()).map(position).enumerate() {
            let from = if i == 0 { 0 } else { self.ends[i - 1] as usize };
            let end = patch.ends[j] as usize;
            let stop = from + (end - begin);
            body[from..stop].copy_from_slice(&input[begin..end]);
            let old = self.ends[i];
            if old != stop as u32 {
                for value in &mut self.ends[i..next(j)] {
                    *value = stop as u32 + (*value - old);
                }
            }
            begin = end;
        }
        self.frame.truncate(plan.total);
        self.frame[20..24].copy_from_slice(&plan.payload);
    }

    fn copy_with_patch(&self, positions: &[usize], patch: &Self, plan: PatchPlan) -> Result<Self> {
        let PatchPlan {
            total,
            payload,
            same_widths,
        } = plan;
        let mut frame = Vec::new();
        let mut ends = Vec::new();
        frame.try_reserve_exact(total)?;
        ends.try_reserve_exact(self.len())?;
        if positions.len() == self.len() {
            frame.extend_from_slice(&patch.frame);
            ends.extend_from_slice(&patch.ends);
            return Ok(Self::new(frame, self.start, ends, self.limits));
        }
        if same_widths && positions.len() <= self.len() / 4 {
            frame.extend_from_slice(&self.frame);
            ends.extend_from_slice(&self.ends);
            let mut copy = Self::new(frame, self.start, ends, self.limits);
            copy.overwrite(positions.iter().copied(), patch);
            return Ok(copy);
        }
        let base = self.view();
        let changed = patch.view();
        frame.extend_from_slice(base.header);
        frame[20..24].copy_from_slice(&payload);
        let mut first = 0;
        let mut cursor = 0;
        // Destinations have already passed the strict order and bounds checks.
        // Copy each contiguous patch run with a single offset adjustment.
        for range in Runs::Positions(positions) {
            base.append(first..range.start, &mut frame, &mut ends);
            let stop = cursor + range.len();
            changed.append(cursor..stop, &mut frame, &mut ends);
            cursor = stop;
            first = range.end;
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

    /// Borrow the validated rows for code shared with other indexed sources.
    pub fn view(&self) -> FrameRows<'_> {
        FrameRows::checked(&self.frame, self.start, &self.ends, &self.limits)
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

    /// Prepare a checked half-open range in constant time, with no positions
    /// array. A nonempty range produces exactly one borrowed row segment.
    pub fn select_range(&self, rows: Range<usize>) -> Result<RowSelection<'_>> {
        self.view().select_range(rows)
    }

    /// Copy authorized positions in caller order. Repeats are allowed.
    /// Errors leave the destination empty.
    pub fn copy_selected_into(&self, positions: &[usize], out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        self.select(positions)?.write_into(out)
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
            .write_into(out)
    }
}

/// A checked, read-only index over a frame. A view borrows the bytes, offsets
/// and limits of its source. A selection cannot outlive any of them.
#[derive(Clone, Copy)]
pub struct FrameRows<'a> {
    header: &'a [u8],
    body: &'a [u8],
    ends: &'a [u32],
    limits: &'a Limits,
}

impl<'a> FrameRows<'a> {
    pub(crate) fn checked(
        frame: &'a [u8],
        start: usize,
        ends: &'a [u32],
        limits: &'a Limits,
    ) -> Self {
        let (header, body) = frame.split_at(start);
        Self {
            header,
            body,
            ends,
            limits,
        }
    }

    /// Number of validated records.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether the frame contains no records.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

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

    fn range(self, range: Range<usize>, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        self.select_range(range)?.write_into(out)
    }

    /// Select a checked half-open range in constant time, including an empty page.
    pub fn select_range(self, range: Range<usize>) -> Result<RowSelection<'a>> {
        // A subset of a checked source cannot exceed its row or cell limits.
        let size = row_span(self.ends, &range)?.len();
        let count = wire::len32(range.len())?;
        self.selection(Runs::Range(range), count, size)
    }

    fn offset(&self, i: usize) -> usize {
        row_offset(self.ends, i)
    }

    /// Select authorized row positions in caller order, including repeats.
    pub fn select(self, positions: &'a [usize]) -> Result<RowSelection<'a>> {
        // A contiguous order is common for page requests and complete
        // revisions. Confirm every interior position before using the range.
        if let Some(&first) = positions.first() {
            if positions.len() >= 4
                && positions.len() <= self.ends.len().saturating_sub(first)
                && positions.last() == Some(&(first + positions.len() - 1))
                && positions.iter().copied().eq(first..first + positions.len())
            {
                return self.select_range(first..first + positions.len());
            }
        }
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
        self.selection(Runs::Positions(positions), count, size)
    }

    fn selection(self, runs: Runs<'a>, count: [u8; 4], size: usize) -> Result<RowSelection<'a>> {
        let payload = wire::len32(size)?;
        let frame_len = self.header.len().checked_add(size).ok_or(Error::Capacity)?;
        self.limits.frame(frame_len)?;
        Ok(RowSelection {
            source: self,
            runs,
            count,
            payload,
            frame_len,
            prefix: None,
        })
    }
}

#[derive(Clone)]
enum Runs<'a> {
    Range(Range<usize>),
    Positions(&'a [usize]),
}

impl Iterator for Runs<'_> {
    type Item = Range<usize>;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Range(range) => (range.start < range.end).then(|| std::mem::take(range)),
            Self::Positions(rows) => {
                let (&first, rest) = rows.split_first()?;
                *rows = rest;
                let mut stop = first + 1;
                while rows.first() == Some(&stop) {
                    stop += 1;
                    *rows = &rows[1..];
                }
                Some(first..stop)
            }
        }
    }
}

/// A borrowed selection whose indices, payload size and limits have been checked.
/// Preparation takes constant time for a range or one pass over a list of
/// positions. Neither operation allocates storage.
pub struct RowSelection<'a> {
    source: FrameRows<'a>,
    runs: Runs<'a>,
    count: [u8; 4],
    payload: [u8; 4],
    frame_len: usize,
    prefix: Option<[u8; 20]>,
}

/// One borrowed part of a checked output. Header fragments precede all row runs.
#[derive(Clone, Copy, Debug)]
pub struct RowSegment<'a> {
    /// Append these bytes in iteration order.
    pub bytes: &'a [u8],
    /// Start in the original General or Compact frame for a run of whole rows.
    /// Header fragments have no offset and must be sent literally.
    pub frame_offset: Option<usize>,
}

/// A preflighted General delta. The caller provides the complete set of
/// destination positions for this authorized stream. The selected rows may
/// come from a different ordering or a smaller batch.
#[cfg(feature = "delta")]
pub struct PreparedDelta<'a> {
    rows: RowSelection<'a>,
    header: [u8; crate::delta::PREFIX],
    positions: &'a [usize],
    len: usize,
}

#[cfg(feature = "delta")]
impl PreparedDelta<'_> {
    /// Exact size including checkpoint, positions and frame.
    pub fn byte_len(&self) -> usize {
        self.len
    }

    /// Fill a caller-owned buffer. An incorrect size leaves it untouched.
    pub fn write_exact(&self, out: &mut [u8]) -> Result<()> {
        if out.len() != self.len {
            return Err(Error::Invalid("delta buffer size"));
        }
        let (header, rest) = out.split_at_mut(self.header.len());
        header.copy_from_slice(&self.header);
        let (indices, body) = rest.split_at_mut(self.positions.len() * 4);
        for (dst, &i) in indices.chunks_exact_mut(4).zip(self.positions) {
            dst.copy_from_slice(&(i as u32).to_le_bytes());
        }
        self.rows.write_exact(body)
    }

    /// Replace the contents of a reusable vector. An allocation error leaves it empty.
    #[inline]
    pub fn write_into(&self, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        out.try_reserve(self.len)?;
        out.extend_from_slice(&self.header);
        for &i in self.positions {
            out.extend_from_slice(&(i as u32).to_le_bytes());
        }
        self.rows.append_reserved(out);
        Ok(())
    }
}

impl<'a> RowSelection<'a> {
    /// Turn a General selection into a delta for an authorized checkpoint.
    /// Each selected row replaces the corresponding position in `base`. Supply
    /// every changed position exactly once, in increasing destination order.
    /// The caller is responsible for stable membership, order and schema.
    /// A selection with a snapshot prefix is rejected.
    #[cfg(feature = "delta")]
    #[inline]
    pub fn delta(
        self,
        base: crate::Checkpoint,
        revision: u64,
        positions: &'a [usize],
    ) -> Result<PreparedDelta<'a>> {
        if self.source.header[4] != crate::layout::GENERAL {
            return Err(Error::LayoutMismatch);
        }
        if self.prefix.is_some() || positions.len() != u32::from_le_bytes(self.count) as usize {
            return Err(Error::Invalid("delta selection"));
        }
        let header = base.delta_header(revision, positions.len())?;
        let fields = u16::from_le_bytes([self.source.header[6], self.source.header[7]]);
        self.source.limits.check(base.count, fields as usize)?;
        // The header validated the count fits in u32. All accepted positions
        // therefore fit the four-byte entries emitted by either writer.
        crate::delta::check_indices(positions.iter().copied(), base.count)?;
        let len = positions
            .len()
            .checked_mul(4)
            .and_then(|n| n.checked_add(header.len()))
            .and_then(|n| n.checked_add(self.frame_len))
            .ok_or(Error::Capacity)?;
        self.source.limits.frame(len)?;
        Ok(PreparedDelta {
            rows: self,
            header,
            positions,
            len,
        })
    }

    /// Attach or replace the complete snapshot header. The limit covers both
    /// the header and the frame. Authority and stream assignment belong to the caller.
    #[cfg(feature = "delta")]
    pub fn snapshot(mut self, stream: u64, revision: u64) -> Result<Self> {
        let page = crate::Checkpoint {
            stream,
            revision,
            count: u32::from_le_bytes(self.count) as usize,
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
        self.segments().for_each(|part| {
            let chunk = part.bytes;
            let end = next + chunk.len();
            out[next..end].copy_from_slice(chunk);
            next = end;
        });
        Ok(())
    }

    /// Write a complete frame or snapshot into reusable storage. Allocation
    /// failure clears the destination without releasing its capacity.
    pub fn write_into(&self, out: &mut Vec<u8>) -> Result<()> {
        out.clear();
        out.try_reserve(self.byte_len())?;
        self.append_reserved(out);
        Ok(())
    }

    fn append_reserved(&self, out: &mut Vec<u8>) {
        append_header(
            out,
            self.source.header,
            self.count,
            self.payload,
            self.prefix.as_ref(),
        );
        for part in self.body_segments() {
            out.extend_from_slice(part.bytes);
        }
    }

    /// Borrow the complete output in wire order without allocating or copying.
    /// Consecutive source positions form one run. Repeats remain distinct.
    /// Concatenation equals [`Self::write_exact`], including any snapshot prefix.
    ///
    /// Offsets are relative to the original frame, excluding any enclosing
    /// snapshot. Associate them only with the exact source and authority used
    /// for this selection. Never grant access to the rest of the source.
    pub fn segments<'s>(&'s self) -> impl Iterator<Item = RowSegment<'s>> + use<'s, 'a> {
        let literal = |bytes: &'s [u8]| RowSegment {
            bytes,
            frame_offset: None,
        };
        let source = &self.source;
        let headers = [
            literal(&source.header[..16]),
            literal(&self.count),
            literal(&self.payload),
            literal(&source.header[24..]),
        ];
        self.prefix
            .iter()
            .map(move |p| literal(p))
            .chain(headers)
            .chain(self.body_segments())
    }

    fn body_segments<'s>(&'s self) -> impl Iterator<Item = RowSegment<'s>> + use<'s, 'a> {
        let source = &self.source;
        self.runs.clone().map(move |rows| {
            let start = source.offset(rows.start);
            RowSegment {
                bytes: &source.body[start..source.offset(rows.end)],
                frame_offset: Some(source.header.len() + start),
            }
        })
    }
}
