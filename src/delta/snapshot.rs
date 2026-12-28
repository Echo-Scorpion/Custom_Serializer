use super::{take, wide, Checkpoint, Delta, PendingRefresh, Snapshot};
use crate::{decode_into_with_limits, decode_with_limits, Error, Layout, Limits, Record, Result};

/// Which kind of update the receiver has committed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refresh {
    /// Installed a complete, newer snapshot of the same selection.
    Full,
    /// Applied the given number of row replacements to an exact base.
    Delta(usize),
}

pub(super) fn envelope(stream: u64, mut bytes: &[u8], limits: Limits) -> Result<(u64, &[u8])> {
    limits.frame(bytes.len())?;
    if take(&mut bytes, 4)? != b"CSS1" {
        return Err(Error::Magic);
    }
    if wide(&mut bytes)? != stream {
        return Err(Error::SnapshotMismatch);
    }
    let revision = wide(&mut bytes)?;
    Ok((revision, bytes))
}

pub(super) fn recovery(current: Checkpoint, bytes: &[u8], limits: Limits) -> Result<(u64, &[u8])> {
    let (revision, frame) = envelope(current.stream, bytes, limits)?;
    let count = frame.get(16..20).ok_or(Error::Truncated)?;
    if revision <= current.revision
        || u32::from_le_bytes(count.try_into().unwrap()) as usize != current.count
    {
        return Err(Error::SnapshotMismatch);
    }
    Ok((revision, frame))
}

impl<R> Snapshot<R> {
    /// Apply a delta or recover with a complete newer snapshot of this stream.
    /// On any error the current revision and all records stay unchanged.
    pub fn refresh<'a>(&mut self, bytes: &'a [u8]) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        self.refresh_reusing(bytes, &mut Vec::new(), Limits::default())
    }

    /// Reuse storage for either kind of update. Success leaves displaced
    /// records in `spare`. Failure clears it. Keep it private to this stream.
    pub fn refresh_reusing<'a>(
        &mut self,
        bytes: &'a [u8],
        spare: &mut Vec<R>,
        limits: Limits,
    ) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        self.refresh_checked(bytes, spare, limits, |_| Ok(()))
    }

    /// Validate a complete update against application rules before committing.
    ///
    /// `validate` runs exactly once after decoding, including for a delta
    /// with no changes. It can compare a trusted target revision, check stable
    /// keys, update tentative totals or recheck access. Return an error to
    /// reject the whole update. Ordinary decoding errors skip the callback.
    ///
    /// An error clears `spare` and leaves the current snapshot unchanged.
    /// Success leaves the displaced rows in `spare`. Keep this storage private
    /// to the stream. Publish any application side effects only after success.
    pub fn refresh_checked<'a>(
        &mut self,
        bytes: &'a [u8],
        spare: &mut Vec<R>,
        limits: Limits,
        validate: impl FnOnce(PendingRefresh<'_, R>) -> Result<()>,
    ) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        let result = if bytes.starts_with(b"CSD1") {
            self.apply_inner(bytes, spare, limits, validate)
                .map(Refresh::Delta)
        } else {
            self.replace(bytes, spare, limits, validate)
        };
        if result.is_err() {
            spare.clear();
        }
        result
    }

    fn replace<'a>(
        &mut self,
        bytes: &'a [u8],
        spare: &mut Vec<R>,
        limits: Limits,
        validate: impl FnOnce(PendingRefresh<'_, R>) -> Result<()>,
    ) -> Result<Refresh>
    where
        R: Record<'a>,
    {
        let (revision, frame) = recovery(self.checkpoint(), bytes, limits)?;
        decode_into_with_limits(frame, spare, limits)?;
        validate(PendingRefresh {
            before: self,
            revision,
            indices: None,
            staged: spare,
        })?;
        std::mem::swap(&mut self.rows, spare);
        self.revision = revision;
        Ok(Refresh::Full)
    }

    /// Compare snapshots of the same ordered selection. Send a delta up to
    /// `max_changes` inclusive, otherwise a complete snapshot in `layout`.
    /// The cutoff counts records. It does not predict byte size or suppress errors.
    pub fn encode_since<'a>(
        &self,
        base: &Self,
        max_changes: usize,
        layout: Layout,
        limits: Limits,
    ) -> Result<Vec<u8>>
    where
        R: Record<'a>,
    {
        if self.stream != base.stream {
            return Err(Error::SnapshotMismatch);
        }
        if let Some(bytes) = Delta::encode_if_sparse_with_limits(
            base,
            self.revision,
            &self.rows,
            None,
            max_changes,
            limits,
        )? {
            return Ok(bytes);
        }
        let mut out = Vec::new();
        self.encode_into(layout, &mut out, limits)?;
        Ok(out)
    }

    /// Encode a complete snapshot, including its stream and revision.
    pub fn encode<'a>(&self, layout: Layout) -> Result<Vec<u8>>
    where
        R: Record<'a>,
    {
        let mut out = Vec::new();
        self.encode_into(layout, &mut out, Limits::default())?;
        Ok(out)
    }

    /// Write a complete snapshot in one pass. The byte limit includes the
    /// envelope. On error, clear the destination while keeping its capacity.
    pub fn encode_into<'a>(&self, layout: Layout, out: &mut Vec<u8>, limits: Limits) -> Result<()>
    where
        R: Record<'a>,
    {
        let prefix = self.checkpoint().snapshot_header();
        out.clear();
        let result = layout.snapshot(&self.rows, out, limits, &prefix);
        if result.is_err() {
            out.clear();
        }
        result
    }

    /// Open an initial complete snapshot for an independently authorized stream.
    /// This does not test freshness against a previous snapshot.
    pub fn decode<'a>(stream: u64, bytes: &'a [u8]) -> Result<Self>
    where
        R: Record<'a>,
    {
        Self::decode_with_limits(stream, bytes, Limits::default())
    }

    /// Open a complete snapshot under explicit resource limits.
    pub fn decode_with_limits<'a>(stream: u64, bytes: &'a [u8], limits: Limits) -> Result<Self>
    where
        R: Record<'a>,
    {
        let (revision, frame) = envelope(stream, bytes, limits)?;
        Ok(Self::new(
            stream,
            revision,
            decode_with_limits(frame, limits)?,
        ))
    }
}
