//! Keep the exact General representation through authorized revisions.
use super::{
    delta_envelope, position_at,
    snapshot::{envelope, recovery},
    Checkpoint, Refresh,
};
use crate::{Error, Limits, PreparedBatch, Record, Result, RowSelection, Template};

/// A checked General snapshot stored as wire bytes and row ends.
///
/// Read through [`PreparedBatch::records`] to convert only selected records.
/// A template validates the primitive representation. The application checks
/// any custom adapters, stream identity, access and freshness separately.
pub struct FrameSnapshot<'schema> {
    template: &'schema Template,
    limits: Limits,
    current: Checkpoint,
    batch: PreparedBatch,
}

impl Template {
    /// Open a complete snapshot for a separately authorized stream. The entire
    /// General message must fit the frame limit, including the envelope.
    /// The retained index costs four bytes per record.
    pub fn open_snapshot(
        &self,
        stream: u64,
        bytes: &[u8],
        limits: Limits,
    ) -> Result<FrameSnapshot<'_>> {
        let (revision, frame) = envelope(stream, bytes, limits)?;
        let batch = self.prepare_frame(frame, limits)?;
        let current = Checkpoint {
            stream,
            revision,
            count: batch.len(),
        };
        Ok(FrameSnapshot {
            template: self,
            limits,
            current,
            batch,
        })
    }
}

impl FrameSnapshot<'_> {
    /// The stream, revision and count of the accepted frame.
    pub fn checkpoint(&self) -> Checkpoint {
        self.current
    }

    /// The accepted frame. This contains all rows within the stream.
    pub fn batch(&self) -> &PreparedBatch {
        &self.batch
    }

    /// The complete snapshot at the current revision, ready for delivery.
    pub fn message(&self) -> Result<RowSelection<'_>> {
        self.batch
            .select_range(0..self.batch.len())?
            .snapshot(self.current.stream, self.current.revision)
    }

    /// Apply a delta or a complete newer General snapshot of this stream
    /// after a final application check. Validation errors
    /// leave both the frame and its checkpoint unchanged. A successful
    /// callback may still be followed by a size or allocation error.
    /// Commit external effects only after this method succeeds.
    pub fn refresh_checked(
        &mut self,
        mut bytes: &[u8],
        validate: impl FnOnce(PendingFrame<'_>) -> Result<()>,
    ) -> Result<Refresh> {
        let (revision, indices, frame) = if bytes.starts_with(b"CSD1") {
            let (revision, positions) = delta_envelope(
                self.current,
                self.template.fields().len(),
                &mut bytes,
                self.limits,
            )?;
            let count = bytes.get(16..20).ok_or(Error::Truncated)?;
            if u32::from_le_bytes(count.try_into().unwrap()) as usize != positions.len() / 4 {
                return Err(Error::Invalid("delta count"));
            }
            (revision, Some(positions), bytes)
        } else {
            let (revision, frame) = recovery(self.current, bytes, self.limits)?;
            (revision, None, frame)
        };
        let patch = self.template.prepare_frame(frame, self.limits)?;
        let pending = PendingFrame {
            before: self,
            revision,
            indices,
            patch: &patch,
        };
        let kind = pending.kind();
        validate(pending)?;
        if let Some(positions) = indices {
            self.batch.replace_with_prefix(
                patch.len(),
                |i| position_at(positions, i),
                &patch,
                self.current.snapshot_header().len(),
            )?;
        } else {
            self.batch = patch;
        }
        self.current.revision = revision;
        Ok(kind)
    }
}

/// A proposed General update. All primitive cells, positions and the base
/// checkpoint have been checked. The current snapshot is still unchanged.
pub struct PendingFrame<'a> {
    before: &'a FrameSnapshot<'a>,
    revision: u64,
    indices: Option<&'a [u8]>,
    patch: &'a PreparedBatch,
}

impl<'a> PendingFrame<'a> {
    /// The last accepted frame.
    pub fn before(&self) -> &FrameSnapshot<'_> {
        self.before
    }

    /// The proposed checkpoint for this stream.
    pub fn target(&self) -> Checkpoint {
        Checkpoint {
            revision: self.revision,
            ..self.before.current
        }
    }

    /// A complete recovery or the number of supplied replacements.
    pub fn kind(&self) -> Refresh {
        if self.indices.is_some() {
            Refresh::Delta(self.patch.len())
        } else {
            Refresh::Full
        }
    }

    /// Decode old and proposed records at the supplied positions. Check
    /// the requested type before returning the iterator, even when empty.
    /// Each side charges its offsets and one record to its storage limit.
    /// Conversions are fallible. Visit all replacements to check all adapters.
    pub fn changes<R: Record<'a>>(
        &self,
    ) -> Result<
        impl ExactSizeIterator<Item = Result<(usize, R, R)>> + DoubleEndedIterator + use<'a, R>,
    > {
        let old = self.before.batch.reader::<R>()?;
        let new = self.patch.reader::<R>()?;
        let indices = self.indices;
        Ok(crate::rows::indexed(self.patch.len(), move |slot| {
            let i = indices.map_or(slot, |list| position_at(list, slot));
            Ok((i, old(i)?, new(slot)?))
        }))
    }
}
