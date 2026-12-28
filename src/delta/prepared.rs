use super::{position_at, PendingRefresh, Refresh, Snapshot};
use crate::{Error, General, Limits, PreparedBatch, Record, Result, RowSelection};

/// A typed snapshot and its prepared General frame, advanced together.
///
/// Prefer this when updates are sparse and readers also require complete
/// messages or pages. The frame is encoded from the accepted typed values,
/// even after recovering from a different layout. Use stable records and
/// deterministic adapters. Interior mutation or external changes to borrowed
/// values would invalidate the correspondence between records and bytes.
pub struct PreparedSnapshot<R> {
    state: Snapshot<R>,
    batch: PreparedBatch,
    limits: Limits,
}

impl<R> Snapshot<R> {
    /// Retain the typed rows and a General frame for repeated delivery.
    pub fn prepare<'a>(self) -> Result<PreparedSnapshot<R>>
    where
        R: Record<'a>,
    {
        self.prepare_with_limits(Limits::default())
    }

    /// Count the stored records plus four offset bytes per row toward row
    /// storage. Charge the complete General message, including its envelope,
    /// to the frame limit. The same bounds apply at every revision.
    pub fn prepare_with_limits<'a>(self, limits: Limits) -> Result<PreparedSnapshot<R>>
    where
        R: Record<'a>,
    {
        let row_bytes = std::mem::size_of::<R>()
            .checked_add(std::mem::size_of::<u32>())
            .ok_or(Error::Capacity)?;
        if self.rows.len() > limits.max_row_storage / row_bytes {
            return Err(Error::Limit("row storage"));
        }
        let batch = General::prepare_with_limits(&self.rows, limits)?;
        let ready = PreparedSnapshot {
            state: self,
            batch,
            limits,
        };
        ready.message()?;
        Ok(ready)
    }
}

impl<R> PreparedSnapshot<R> {
    /// The accepted rows, stream and revision.
    pub fn state(&self) -> &Snapshot<R> {
        &self.state
    }

    /// The complete frame and row boundaries, for authorized selections.
    /// Use a fresh stream for each distinct selection and scope.
    pub fn batch(&self) -> &PreparedBatch {
        &self.batch
    }

    /// A complete General snapshot at the current checkpoint. Write into
    /// caller storage or borrow the segments until the next mutable access.
    pub fn message(&self) -> Result<RowSelection<'_>> {
        self.batch
            .select_range(0..self.batch.len())?
            .snapshot(self.state.stream, self.state.revision)
    }

    /// Discard the prepared frame and return the current snapshot.
    pub fn into_snapshot(self) -> Snapshot<R> {
        self.state
    }

    /// Accept an independently authorized delta or full recovery.
    pub fn refresh<'a>(&mut self, bytes: &'a [u8]) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        self.refresh_checked(bytes, &mut Vec::new(), |_| Ok(()))
    }

    /// Apply the same host checks as [`Snapshot::refresh_checked`]. A sparse
    /// delta re-encodes only the supplied rows. Changing their widths can
    /// move other bytes. A complete recovery rebuilds the General frame.
    ///
    /// Errors clear `spare` and leave both representations unchanged. Even
    /// after the callback accepts, encoding or a size check can still fail.
    /// Publish side effects only after success. Budget temporary storage for
    /// displaced records and the prepared patch in
    /// addition to the retained state. Keep scratch private to this stream.
    pub fn refresh_checked<'a>(
        &mut self,
        bytes: &'a [u8],
        spare: &mut Vec<R>,
        validate: impl FnOnce(PendingRefresh<'_, R>) -> Result<()>,
    ) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        let Self {
            state,
            batch,
            limits,
        } = self;
        state.refresh_checked(bytes, spare, *limits, |pending| {
            let prefix = pending.target().snapshot_header().len();
            let rows = pending.staged;
            let indices = pending.indices;
            validate(pending)?;
            if rows.is_empty() {
                return Ok(());
            }

            let patch = General::prepare_with_limits(rows, *limits)?;
            // The decoder verified count, order and uniqueness. A change
            // for every row covers the full selection in its original order.
            if rows.len() == batch.len() {
                limits.frame(
                    patch
                        .as_bytes()
                        .len()
                        .checked_add(prefix)
                        .ok_or(Error::Capacity)?,
                )?;
                *batch = patch;
                return Ok(());
            }
            let indices = indices.ok_or(Error::SnapshotMismatch)?;
            // Final fallible step. On success the typed reader now only
            // swaps validated rows and advances its revision.
            batch.replace_with_prefix(rows.len(), |i| position_at(indices, i), &patch, prefix)
        })
    }
}
