use crate::{Error, Result};

/// Limits apply independently to each frame. A value limit counts UTF-8 bytes,
/// not Unicode characters. Owned row storage excludes child allocations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_frame_bytes: usize,
    pub max_rows: usize,
    pub max_fields: usize,
    pub max_cells: usize,
    pub max_value_bytes: usize,
    pub max_row_storage: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_frame_bytes: 64 * 1024 * 1024,
            max_rows: 1_000_000,
            max_fields: 1024,
            max_cells: 8_000_000,
            max_value_bytes: 8 * 1024 * 1024,
            max_row_storage: 128 * 1024 * 1024,
        }
    }
}
impl Limits {
    /// Shared frame, value, row, cell and field ceilings for interchange with
    /// the Python and TypeScript clients. Rust row storage remains bounded.
    pub fn portable() -> Self {
        Self {
            max_rows: 100_000,
            max_cells: 1_000_000,
            ..Self::default()
        }
    }

    #[inline]
    pub(crate) fn frame(self, n: usize) -> Result<()> {
        if n > self.max_frame_bytes {
            return Err(Error::Limit("frame bytes"));
        }
        Ok(())
    }
    #[inline]
    pub(crate) fn value(self, n: usize) -> Result<()> {
        if n > self.max_value_bytes {
            return Err(Error::Limit("value bytes"));
        }
        Ok(())
    }
    #[inline]
    pub(crate) fn field_value(self, n: usize, max_len: u32) -> Result<()> {
        self.value(n)?;
        if max_len > 0 && n > max_len as usize {
            return Err(Error::Limit("declared field width"));
        }
        Ok(())
    }
    pub(crate) fn check(self, rows: usize, fields: usize) -> Result<()> {
        if rows > self.max_rows {
            return Err(Error::Limit("row count"));
        }
        if fields == 0 || fields > self.max_fields {
            return Err(Error::Limit("field count"));
        }
        if fields.checked_mul(rows).ok_or(Error::Capacity)? > self.max_cells {
            return Err(Error::Limit("cell count"));
        }
        Ok(())
    }
    pub(crate) fn storage<R>(self, rows: usize) -> Result<()> {
        if core::mem::size_of::<R>()
            .checked_mul(rows)
            .ok_or(Error::Capacity)?
            > self.max_row_storage
        {
            return Err(Error::Limit("row storage"));
        }
        Ok(())
    }
}
