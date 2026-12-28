//! Contiguous revisions of a stable, ordered selection. A stream ID represents
//! one selection and authority scope. It is not a credential.
use crate::layout::GENERAL;
use crate::wire::{header, len32, take, word, RowSize};
use crate::{Error, General, Limits, Record, Result};

#[cfg(feature = "bindings")]
mod frame;
#[cfg(feature = "bindings")]
pub use frame::{FrameSnapshot, PendingFrame};
mod prepared;
mod snapshot;
pub use prepared::PreparedSnapshot;
pub use snapshot::Refresh;

pub(crate) const PREFIX: usize = 36;

/// Identifies a known ordered selection without retaining its records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub stream: u64,
    pub revision: u64,
    pub count: usize,
}

impl Checkpoint {
    pub(crate) fn snapshot_header(self) -> [u8; 20] {
        let mut bytes = [0; 20];
        bytes[..4].copy_from_slice(b"CSS1");
        bytes[4..12].copy_from_slice(&self.stream.to_le_bytes());
        bytes[12..].copy_from_slice(&self.revision.to_le_bytes());
        bytes
    }

    pub(crate) fn delta_header(self, revision: u64, changed: usize) -> Result<[u8; PREFIX]> {
        if revision <= self.revision {
            return Err(Error::SnapshotMismatch);
        }
        if changed > self.count {
            return Err(Error::Invalid("delta count"));
        }
        let mut bytes = [0; PREFIX];
        bytes[..4].copy_from_slice(b"CSD1");
        bytes[4..12].copy_from_slice(&self.stream.to_le_bytes());
        bytes[12..20].copy_from_slice(&self.revision.to_le_bytes());
        bytes[20..28].copy_from_slice(&revision.to_le_bytes());
        bytes[28..32].copy_from_slice(&len32(self.count)?);
        bytes[32..].copy_from_slice(&len32(changed)?);
        Ok(bytes)
    }
}

/// A fully decoded update, borrowed for inspection before the first swap.
/// The stream and row count are fixed for the lifetime of a snapshot.
pub struct PendingRefresh<'a, R> {
    before: &'a Snapshot<R>,
    revision: u64,
    indices: Option<&'a [u8]>,
    staged: &'a [R],
}

impl<R> PendingRefresh<'_, R> {
    /// Snapshot that remains current if this update is rejected.
    pub fn before(&self) -> &Snapshot<R> {
        self.before
    }

    /// Proposed checkpoint, including the revision supplied by the sender.
    pub fn target(&self) -> Checkpoint {
        Checkpoint {
            revision: self.revision,
            ..self.before.checkpoint()
        }
    }

    /// Whether this replaces all rows or only explicit positions.
    pub fn kind(&self) -> Refresh {
        match self.indices {
            Some(_) => Refresh::Delta(self.staged.len()),
            None => Refresh::Full,
        }
    }

    /// Visit (position, previous row, proposed row) in increasing order.
    /// A full snapshot includes every position. A delta includes every
    /// supplied replacement, even when the old and new values compare equal.
    pub fn changes(
        &self,
    ) -> impl ExactSizeIterator<Item = (usize, &R, &R)> + DoubleEndedIterator + '_ {
        self.staged.iter().enumerate().map(|(slot, new)| {
            let index = match self.indices {
                Some(indices) => position_at(indices, slot),
                None => slot,
            };
            (index, &self.before.rows[index], new)
        })
    }
}

// The delta reader bounds the index buffer and slot count before iteration.
#[inline]
fn position_at(indices: &[u8], slot: usize) -> usize {
    let at = slot * 4;
    u32::from_le_bytes(indices[at..at + 4].try_into().unwrap()) as usize
}

/// A known base for positional row replacements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot<R> {
    stream: u64,
    revision: u64,
    rows: Vec<R>,
}

impl<R> Snapshot<R> {
    /// Create a snapshot. Assign a fresh stream after changing selection or ordering.
    pub fn new(stream: u64, revision: u64, rows: Vec<R>) -> Self {
        Self {
            stream,
            revision,
            rows,
        }
    }
    pub fn stream(&self) -> u64 {
        self.stream
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Keep only the identity required to write future known replacements.
    pub fn checkpoint(&self) -> Checkpoint {
        Checkpoint {
            stream: self.stream,
            revision: self.revision,
            count: self.rows.len(),
        }
    }
    pub fn rows(&self) -> &[R] {
        &self.rows
    }
    pub fn into_rows(self) -> Vec<R> {
        self.rows
    }

    /// Validate all changes before updating the snapshot. Returns the number of replacements.
    pub fn apply<'a>(&mut self, bytes: &'a [u8]) -> Result<usize>
    where
        R: Record<'a>,
    {
        self.apply_with_limits(bytes, Limits::default())
    }

    /// Apply one delta under explicit resource limits.
    pub fn apply_with_limits<'a>(&mut self, bytes: &'a [u8], limits: Limits) -> Result<usize>
    where
        R: Record<'a>,
    {
        self.apply_reusing_with_limits(bytes, &mut Vec::new(), limits)
    }

    /// Stage replacements in caller-owned storage. On success, `spare` holds
    /// the displaced rows in position order. Retain it for the next call to
    /// reuse owned strings and byte buffers. An error leaves the snapshot
    /// unchanged and clears `spare`. Keep the buffer private to this stream.
    pub fn apply_reusing<'a>(&mut self, bytes: &'a [u8], spare: &mut Vec<R>) -> Result<usize>
    where
        R: Record<'a>,
    {
        self.apply_reusing_with_limits(bytes, spare, Limits::default())
    }

    /// Apply a delta with reusable staging storage and explicit limits.
    /// The row storage limit applies to the replacement batch.
    pub fn apply_reusing_with_limits<'a>(
        &mut self,
        bytes: &'a [u8],
        spare: &mut Vec<R>,
        limits: Limits,
    ) -> Result<usize>
    where
        R: Record<'a>,
    {
        let result = self.apply_inner(bytes, spare, limits, |_| Ok(()));
        if result.is_err() {
            spare.clear();
        }
        result
    }

    fn apply_inner<'a>(
        &mut self,
        mut bytes: &'a [u8],
        spare: &mut Vec<R>,
        limits: Limits,
        validate: impl FnOnce(PendingRefresh<'_, R>) -> Result<()>,
    ) -> Result<usize>
    where
        R: Record<'a>,
    {
        let (revision, index) = delta_envelope(
            self.checkpoint(),
            R::SCHEMA.fields.len(),
            &mut bytes,
            limits,
        )?;
        let n = index.len() / 4;
        // Bound decoded storage by the declared change count even for malicious headers.
        let inner = Limits {
            max_rows: n,
            ..limits
        };
        General::decode_into_with_limits(bytes, spare, inner)?;
        if spare.len() != n {
            return Err(Error::Invalid("delta count"));
        }
        validate(PendingRefresh {
            before: self,
            revision,
            indices: Some(index),
            staged: spare,
        })?;
        // All validation and fallible conversions finish before the first swap.
        for (slot, row) in spare.iter_mut().enumerate() {
            let i = position_at(index, slot);
            std::mem::swap(&mut self.rows[i], row);
        }
        self.revision = revision;
        Ok(n)
    }
}

// Both receivers use the same revision, count and index checks before
// decoding the enclosed General frame.
fn delta_envelope<'a>(
    current: Checkpoint,
    fields: usize,
    bytes: &mut &'a [u8],
    limits: Limits,
) -> Result<(u64, &'a [u8])> {
    limits.frame(bytes.len())?;
    if take(bytes, 4)? != b"CSD1" {
        return Err(Error::Magic);
    }
    let stream = wide(bytes)?;
    let base = wide(bytes)?;
    let revision = wide(bytes)?;
    let count = word(bytes)? as usize;
    if current.stream != stream
        || current.revision != base
        || revision <= base
        || current.count != count
    {
        return Err(Error::SnapshotMismatch);
    }
    limits.check(count, fields)?;
    let n = word(bytes)? as usize;
    if n > count {
        return Err(Error::Invalid("delta count"));
    }
    let index = take(bytes, n.checked_mul(4).ok_or(Error::Capacity)?)?;
    check_indices((0..n).map(|slot| position_at(index, slot)), count)?;
    Ok((revision, index))
}

fn wide(data: &mut &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(take(data, 8)?.try_into().unwrap()))
}

pub(crate) fn check_indices(indices: impl Iterator<Item = usize>, count: usize) -> Result<()> {
    let mut min = 0;
    for index in indices {
        if index < min || index >= count {
            return Err(Error::Invalid("delta index"));
        }
        min = index + 1;
    }
    Ok(())
}

/// Encode changes to an existing snapshot. The order and membership must stay stable.
pub struct Delta;

impl Delta {
    /// Find changes by comparing field representations, including signed zero.
    pub fn encode<'a, R: Record<'a>>(
        base: &Snapshot<R>,
        revision: u64,
        rows: &[R],
    ) -> Result<Vec<u8>> {
        Self::encode_with_limits(base, revision, rows, None, Limits::default())
    }
    /// Skip change discovery with a complete, sorted, unique set of changed indices.
    /// The caller is responsible for completeness. Omitted indices remain unchanged.
    pub fn encode_known<'a, R: Record<'a>>(
        base: &Snapshot<R>,
        revision: u64,
        rows: &[R],
        indices: &[usize],
    ) -> Result<Vec<u8>> {
        Self::encode_with_limits(base, revision, rows, Some(indices), Limits::default())
    }
    /// Omit the index list to discover changes, or provide all changed positions.
    pub fn encode_with_limits<'a, R: Record<'a>>(
        base: &Snapshot<R>,
        revision: u64,
        rows: &[R],
        known: Option<&[usize]>,
        limits: Limits,
    ) -> Result<Vec<u8>> {
        // At most one change can be emitted per row.
        Self::encode_if_sparse_with_limits(base, revision, rows, known, rows.len(), limits)?
            .ok_or(Error::Invalid("delta count"))
    }

    /// Return a delta when at most `max_changes` rows differ. Otherwise
    /// stop comparing and return `Ok(None)` so the caller can encode a full page.
    /// This decision does not validate the remaining rows. A stale base is an error.
    pub fn encode_if_sparse<'a, R: Record<'a>>(
        base: &Snapshot<R>,
        revision: u64,
        rows: &[R],
        max_changes: usize,
    ) -> Result<Option<Vec<u8>>> {
        Self::encode_if_sparse_with_limits(
            base,
            revision,
            rows,
            None,
            max_changes,
            Limits::default(),
        )
    }

    /// Apply a change budget and explicit resource limits. A supplied position
    /// list must be complete, strictly increasing and in range even if over budget.
    pub fn encode_if_sparse_with_limits<'a, R: Record<'a>>(
        base: &Snapshot<R>,
        revision: u64,
        rows: &[R],
        known: Option<&[usize]>,
        max_changes: usize,
        limits: Limits,
    ) -> Result<Option<Vec<u8>>> {
        if base.rows.len() != rows.len() || revision <= base.revision {
            return Err(Error::SnapshotMismatch);
        }
        R::VALIDATION?;
        let fields = R::SCHEMA.fields;
        limits.check(rows.len(), fields.len())?;
        let mut found = Vec::new();
        let indices = if let Some(list) = known {
            check_indices(list.iter().copied(), rows.len())?;
            if list.len() > max_changes {
                return Ok(None);
            }
            list
        } else {
            for (i, (old, new)) in base.rows.iter().zip(rows).enumerate() {
                if !old.wire_eq(new)? {
                    if found.len() == max_changes {
                        return Ok(None);
                    }
                    found.try_reserve(1)?;
                    found.push(i);
                }
            }
            &found
        };
        let mut out = Vec::new();
        Self::write(
            base.checkpoint(),
            revision,
            indices.iter().map(|&i| (i, &rows[i])),
            &mut out,
            limits,
        )?;
        Ok(Some(out))
    }

    /// Write a complete, sorted set of replacements using only a checkpoint.
    /// The producer must account for every changed position.
    pub fn encode_changes<'a, R: Record<'a>>(
        base: Checkpoint,
        revision: u64,
        changes: &[(usize, R)],
    ) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        Self::encode_changes_into(base, revision, changes, &mut out, Limits::default())?;
        Ok(out)
    }

    /// Write a sparse update into a reusable buffer. Errors leave it empty.
    pub fn encode_changes_into<'a, R: Record<'a>>(
        base: Checkpoint,
        revision: u64,
        changes: &[(usize, R)],
        out: &mut Vec<u8>,
        limits: Limits,
    ) -> Result<()> {
        crate::output::replace(out, |out| {
            if revision <= base.revision {
                return Err(Error::SnapshotMismatch);
            }
            R::VALIDATION?;
            limits.check(base.count, R::SCHEMA.fields.len())?;
            check_indices(changes.iter().map(|pair| pair.0), base.count)?;
            Self::write(
                base,
                revision,
                changes.iter().map(|(i, row)| (*i, row)),
                out,
                limits,
            )
        })
    }

    // Both callers verify the checkpoint, schema and positions before writing.
    fn write<'a, 'row, R: Record<'a> + 'row>(
        base: Checkpoint,
        revision: u64,
        changes: impl ExactSizeIterator<Item = (usize, &'row R)>,
        out: &mut Vec<u8>,
        limits: Limits,
    ) -> Result<()> {
        let fields = R::SCHEMA.fields;
        let inner = changes
            .len()
            .checked_mul(4)
            .and_then(|n| n.checked_add(PREFIX))
            .ok_or(Error::Capacity)?;
        let start = inner
            .checked_add(crate::wire::HEADER + fields.len() * 12)
            .ok_or(Error::Capacity)?;
        limits.frame(start)?;
        let size = const { RowSize::general(R::SCHEMA.fields) };
        let count = changes.len();
        let capacity = size.initial(start, count, limits);
        let prefix = base.delta_header(revision, count)?;
        crate::output::initialize::<GENERAL>(out, capacity, limits)?;
        out[..PREFIX].copy_from_slice(&prefix);
        header::<R, GENERAL>(count, &mut out[inner..start])?;
        let mut writer = crate::RowWriter::<GENERAL> {
            out,
            limits,
            cursor: start,
        };
        for (i, (index, row)) in changes.enumerate() {
            let at = PREFIX + i * 4;
            writer.out[at..at + 4].copy_from_slice(&len32(index)?);
            size.sample(&mut writer, start, i, count)?;
            row.visit(&mut writer)?;
        }
        writer.out.truncate(writer.cursor);
        let length = len32(out.len() - start)?;
        out[inner + 20..inner + 24].copy_from_slice(&length);
        Ok(())
    }
}
