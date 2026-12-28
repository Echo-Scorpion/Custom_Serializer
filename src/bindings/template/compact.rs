use super::{CompactCells, Template};
use crate::layout::COMPACT;
use crate::{Error, Limits, Result, Value};
use std::borrow::Cow;

/// A Compact reader and writer borrowing the schema of a [`Template`].
/// Construct it with [`Template::compact`]. The input template itself
/// remains a trusted, empty General frame.
#[derive(Clone, Copy, Debug)]
pub struct CompactTemplate<'a>(&'a Template);

impl Template {
    /// Select Compact without copying the template or accepting another
    /// wire layout. The original template continues to expect General.
    pub fn compact(&self) -> CompactTemplate<'_> {
        CompactTemplate(self)
    }
}

impl CompactTemplate<'_> {
    /// Check the entire Compact frame, including lengths, canonical integers,
    /// presence and UTF-8. No offsets or decoded rows are retained.
    pub fn validate_frame(&self, frame: &[u8], limits: Limits) -> Result<usize> {
        self.0.check::<COMPACT>(frame, limits, None)
    }

    /// Validate and retain a fresh indexed copy. Each row end requires
    /// four bytes of row storage. Authorization belongs to the caller.
    pub fn prepare_frame(&self, frame: &[u8], limits: Limits) -> Result<crate::PreparedBatch> {
        self.0.retain::<COMPACT>(Cow::Borrowed(frame), limits)
    }

    /// Validate and keep the caller's allocation, including spare capacity.
    /// Use [`crate::PreparedBatch::allocated_bytes`] to charge its full cost.
    pub fn prepare_owned_frame(
        &self,
        frame: Vec<u8>,
        limits: Limits,
    ) -> Result<crate::PreparedBatch> {
        self.0.retain::<COMPACT>(Cow::Owned(frame), limits)
    }

    /// Check every row and borrow the exact input range for later reads.
    /// Offsets use four bytes per row. On failure the vector is empty
    /// and retains its capacity for reuse.
    pub fn index_frame_into<'a>(
        &self,
        frame: &'a [u8],
        offsets: &'a mut Vec<u32>,
        limits: &'a Limits,
    ) -> Result<crate::FrameRows<'a>> {
        self.0.index::<COMPACT>(frame, offsets, limits)
    }

    /// Visit Compact rows in field order. Text and bytes borrow the frame.
    /// One scratch row counts toward the row storage limit for nonempty
    /// frames. Defer publishing results until all rows have succeeded.
    pub fn try_decode<'a, E: From<Error>>(
        &self,
        data: &'a [u8],
        limits: Limits,
        visit: impl FnMut(&[Value<'a>]) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.0.decode::<COMPACT, E>(data, limits, visit)
    }

    /// Encode in a reusable destination. Each visit supplies every field
    /// exactly once. An error leaves the destination empty.
    pub fn try_encode_into<E: From<Error>>(
        &self,
        count: usize,
        out: &mut Vec<u8>,
        limits: Limits,
        visit: impl FnMut(usize, &mut CompactCells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.0.packet(
            count,
            out,
            limits,
            || Ok(([], 0)),
            visit,
            |_, _, _, ()| Ok(()),
        )
    }

    /// Capture a new Compact batch with checked row ends in a single pass.
    /// The returned batch owns its data independently of this template.
    pub fn try_prepare<E: From<Error>>(
        &self,
        count: usize,
        limits: Limits,
        visit: impl FnMut(usize, &mut CompactCells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<crate::PreparedBatch, E> {
        self.0.try_prepare_compact(count, limits, visit)
    }

    /// Write a Compact snapshot directly into the supplied buffer.
    /// The checkpoint fixes the stream, revision and exact row count.
    /// Delta messages always carry General rows.
    #[cfg(feature = "delta")]
    pub fn try_encode_snapshot_into<E: From<Error>>(
        &self,
        page: crate::Checkpoint,
        out: &mut Vec<u8>,
        limits: Limits,
        visit: impl FnMut(usize, &mut CompactCells<'_, '_>) -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.0.packet(
            page.count,
            out,
            limits,
            || Ok((page.snapshot_header(), 20)),
            visit,
            |_, _, _, ()| Ok(()),
        )
    }

    pub(super) fn validate(
        &self,
        mut data: &[u8],
        count: usize,
        limits: Limits,
        mut ends: Option<&mut Vec<u32>>,
    ) -> Result<()> {
        if self.0.scan.uniform_checked_kind().is_some() {
            return self.0.scan.validate(data, count, limits, ends);
        }
        if let Some(offsets) = &mut ends {
            limits.storage::<u32>(count)?;
            offsets.try_reserve_exact(count)?;
        }
        let len = data.len();
        for _ in 0..count {
            for &field in &self.0.fields {
                crate::wire::get::<COMPACT>(&mut data, field, limits)?;
            }
            if let Some(offsets) = &mut ends {
                // The checked header restricts the entire payload to u32.
                offsets.push((len - data.len()) as u32);
            }
        }
        if !data.is_empty() {
            return Err(Error::Invalid("trailing bytes"));
        }
        Ok(())
    }
}
