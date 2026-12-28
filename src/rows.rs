use crate::{wire, Error, Limits, Record, Result, RowReader};
mod index;
mod write;
#[cfg(feature = "delta")]
pub use index::PreparedDelta;
pub use index::{FrameRows, PreparedBatch, RowDirectory, RowIndex, RowSegment, RowSelection};

/// A fallible, forward-only scan of one frame, created with [`crate::rows`].
///
/// Construction checks frame structure. Contents are validated on demand.
/// Retaining records or applying side effects before the last check is the
/// caller's responsibility. Use [`Self::finish`] before committing a result.
#[must_use = "read each result or call finish to validate the frame"]
pub struct Rows<'a, R> {
    data: &'a [u8],
    #[cfg(feature = "columnar")]
    columns: Vec<&'a [u8]>,
    limits: Limits,
    left: usize,
    failed: Option<Error>,
    advance: fn(&mut Self) -> Result<R>,
}

impl<'a, R: Record<'a>> Rows<'a, R> {
    pub(crate) fn open<const L: u8>(data: &'a [u8], limits: Limits) -> Result<Self> {
        let (left, data) = wire::payload::<R, L>(data, limits, R::SCHEMA)?;
        limits.storage::<R>(left.min(1))?;
        #[cfg(feature = "columnar")]
        let (data, columns) = if L == crate::layout::COLUMNAR {
            (&[][..], crate::columnar::split(data, R::SCHEMA, left)?)
        } else {
            (data, Vec::new())
        };
        let scan = Self {
            data,
            #[cfg(feature = "columnar")]
            columns,
            limits,
            left,
            failed: None,
            advance: Self::read::<L>,
        };
        if left == 0 {
            scan.check_end()?;
        }
        Ok(scan)
    }

    fn check_end(&self) -> Result<()> {
        if !self.data.is_empty() {
            return Err(Error::Invalid("trailing bytes"));
        }
        #[cfg(feature = "columnar")]
        if self.columns.iter().any(|column| !column.is_empty()) {
            return Err(Error::Invalid("column length"));
        }
        Ok(())
    }

    fn read<const L: u8>(&mut self) -> Result<R> {
        let mut reader = RowReader::<L> {
            row: &mut self.data,
            #[cfg(feature = "columnar")]
            columns: &mut self.columns,
            present: R::SCHEMA.fields.len(),
            limits: self.limits,
            index: 0,
        };
        let row = R::read(&mut reader)?;
        reader.check_count::<R>()?;
        if self.left == 0 {
            self.check_end()?;
        }
        Ok(row)
    }

    /// Decode and discard every remaining record. If an earlier read failed,
    /// return that error again, even if the iterator was subsequently polled.
    pub fn finish(mut self) -> Result<()> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        for row in &mut self {
            row?;
        }
        Ok(())
    }
}

impl<'a, R: Record<'a>> Iterator for Rows<'a, R> {
    type Item = Result<R>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        self.left -= 1;
        let result = (self.advance)(self);
        if let Err(error) = &result {
            self.left = 0;
            self.failed = Some(error.clone());
        }
        Some(result)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (usize::from(self.left != 0), Some(self.left))
    }
}

impl<'a, R: Record<'a>> std::iter::FusedIterator for Rows<'a, R> {}

// Advance before converting. A mapped range runs its callback on every
// skipped item, including work performed by user-provided adapters.
pub(crate) fn indexed<T>(
    len: usize,
    read: impl Fn(usize) -> T,
) -> impl DoubleEndedIterator<Item = T> + ExactSizeIterator {
    Positions {
        remaining: 0..len,
        read,
    }
}

struct Positions<F> {
    remaining: std::ops::Range<usize>,
    read: F,
}

impl<T, F: Fn(usize) -> T> Iterator for Positions<F> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        self.remaining.next().map(&self.read)
    }

    fn nth(&mut self, n: usize) -> Option<T> {
        self.remaining.nth(n).map(&self.read)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.remaining.size_hint()
    }
}

impl<T, F: Fn(usize) -> T> DoubleEndedIterator for Positions<F> {
    fn next_back(&mut self) -> Option<T> {
        self.remaining.next_back().map(&self.read)
    }

    fn nth_back(&mut self, n: usize) -> Option<T> {
        self.remaining.nth_back(n).map(&self.read)
    }
}

impl<T, F: Fn(usize) -> T> ExactSizeIterator for Positions<F> {}
