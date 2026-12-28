use super::{append_header, row_span, FrameRows, PreparedBatch};
use crate::{wire, Error, Limits, Result};
use std::ops::Range;

/// The schema header and row boundaries of a checked General or Compact frame.
///
/// Keep this in the same protected scope as the source. The host binds `K` to
/// the exact immutable frame and controls access to it. The directory holds no
/// row data and provides no authentication or permission to read any record.
pub struct RowDirectory<K> {
    source: K,
    header: Vec<u8>,
    ends: Vec<u32>,
    limits: Limits,
}

fn copied<T: Copy>(source: &[T]) -> Result<Vec<T>> {
    let mut result = Vec::new();
    result.try_reserve_exact(source.len())?;
    result.extend_from_slice(source);
    Ok(result)
}

impl PreparedBatch {
    /// Retain the row offsets, copy the header and release the frame buffer.
    /// Bind `source` to the complete bytes returned by [`Self::as_bytes`].
    pub fn into_directory<K>(self, source: K) -> Result<RowDirectory<K>> {
        Ok(RowDirectory {
            source,
            header: copied(&self.frame[..self.start])?,
            ends: self.ends,
            limits: self.limits,
        })
    }
}

impl FrameRows<'_> {
    /// Copy only the checked header and row ends. The directory can outlive
    /// this view and its original frame. Bind the exact source as described
    /// in [`RowDirectory`]. An owned batch can reuse its existing row ends
    /// with [`PreparedBatch::into_directory`].
    pub fn directory<K>(self, source: K) -> Result<RowDirectory<K>> {
        Ok(RowDirectory {
            source,
            header: copied(self.header)?,
            ends: copied(self.ends)?,
            limits: *self.limits,
        })
    }
}

impl<K> RowDirectory<K> {
    /// The source binding supplied when this directory was built.
    pub fn source(&self) -> &K {
        &self.source
    }

    /// Number of records in the original checked frame.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether the original frame had no records.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// Heap capacity of the header and offset buffers, including unused space.
    /// Excludes the host binding, this value itself and allocator overhead.
    pub fn allocated_bytes(&self) -> usize {
        self.header
            .capacity()
            .saturating_add(self.ends.capacity() * std::mem::size_of::<u32>())
    }

    /// The exact payload span relative to byte zero of the original frame.
    /// Excludes the schema header and any enclosing snapshot. An empty page
    /// points to its insertion boundary in the original frame.
    pub fn source_range(&self, rows: Range<usize>) -> Result<Range<usize>> {
        let span = row_span(&self.ends, &rows)?;
        // Offsets came from the checked frame, whose length fits in usize.
        Ok(self.header.len() + span.start..self.header.len() + span.end)
    }

    /// Rebuild one ordinary frame using a single authorized range read.
    ///
    /// `fetch` must verify current access and return the exact content at the
    /// supplied coordinates of the bound immutable source, even on a cache hit.
    /// It is called for empty pages too. This method checks the range and byte
    /// count. Equal-length substitutions are indistinguishable here. Use the
    /// normal checked decoder to validate the resulting frame before use.
    ///
    /// An error or unwind leaves `out` empty.
    pub fn try_read_into<B: AsRef<[u8]>, E: From<Error>>(
        &self,
        rows: Range<usize>,
        out: &mut Vec<u8>,
        fetch: impl FnOnce(&K, Range<usize>) -> std::result::Result<B, E>,
    ) -> std::result::Result<(), E> {
        self.read(rows, None, out, fetch)
    }

    /// As [`Self::try_read_into`], with the caller's page stream and revision.
    /// Assign these to the selected page with its exact order and scope. The
    /// snapshot prefix counts toward the frame limit, checked before `fetch`.
    #[cfg(feature = "delta")]
    pub fn try_read_snapshot_into<B: AsRef<[u8]>, E: From<Error>>(
        &self,
        stream: u64,
        revision: u64,
        rows: Range<usize>,
        out: &mut Vec<u8>,
        fetch: impl FnOnce(&K, Range<usize>) -> std::result::Result<B, E>,
    ) -> std::result::Result<(), E> {
        let prefix = crate::Checkpoint {
            stream,
            revision,
            count: rows.len(),
        }
        .snapshot_header();
        self.read(rows, Some(&prefix), out, fetch)
    }

    fn read<B: AsRef<[u8]>, E: From<Error>>(
        &self,
        rows: Range<usize>,
        prefix: Option<&[u8; 20]>,
        out: &mut Vec<u8>,
        fetch: impl FnOnce(&K, Range<usize>) -> std::result::Result<B, E>,
    ) -> std::result::Result<(), E> {
        crate::output::replace(out, |out| {
            let span = self.source_range(rows.clone())?;
            let count = wire::len32(rows.len())?;
            let len = span.len();
            let total = (self.header.len() + len)
                .checked_add(prefix.map_or(0, |p| p.len()))
                .ok_or(Error::Capacity)?;
            self.limits.frame(total)?;
            let payload = wire::len32(len)?;
            out.clear();
            out.try_reserve(total).map_err(Error::from)?;
            let fetched = fetch(&self.source, span)?;
            let bytes = fetched.as_ref();
            if bytes.len() != len {
                return Err(Error::Invalid("fetched byte count").into());
            }
            append_header(out, &self.header, count, payload, prefix);
            out.extend_from_slice(bytes);
            Ok(())
        })
    }
}
