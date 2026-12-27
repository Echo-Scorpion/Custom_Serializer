use crate::{Error, Kind, Result, Value, Wire};
use std::fmt;

/// An owned, immutable string stored inline. N counts UTF-8 bytes, from
/// 1 through 65,535. Prefer borrowed text for large or unbounded fields.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub struct BoundedText<const N: usize> {
    len: u16,
    bytes: [u8; N],
}
impl<const N: usize> BoundedText<N> {
    /// Validate a byte bound without truncating or normalizing the text.
    pub fn new(s: &str) -> Result<Self> {
        if N == 0 || N > u16::MAX as usize {
            return Err(Error::Invalid("inline text width"));
        }
        if s.len() > N {
            return Err(Error::Limit("declared field width"));
        }
        let mut bytes = [0u8; N];
        bytes[..s.len()].copy_from_slice(s.as_bytes());
        Ok(Self {
            len: s.len() as u16,
            bytes,
        })
    }
    pub fn as_str(&self) -> &str {
        // The only constructor takes a valid str, and the bytes are immutable.
        std::str::from_utf8(&self.bytes[..self.len as usize]).expect("valid inline UTF-8")
    }
}
impl<const N: usize> TryFrom<&str> for BoundedText<N> {
    type Error = Error;
    fn try_from(s: &str) -> Result<Self> {
        Self::new(s)
    }
}
impl<const N: usize> AsRef<str> for BoundedText<N> {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}
impl<const N: usize> fmt::Debug for BoundedText<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}
impl<const N: usize> fmt::Display for BoundedText<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
impl<'de, const N: usize> Wire<'de> for BoundedText<N> {
    const KIND: Kind = Kind::Text;
    const MAX_LEN: u32 = {
        assert!(N > 0 && N <= u16::MAX as usize, "invalid inline text width");
        N as u32
    };
    // Only the constructor can create this immutable buffer. Its prefix
    // was already validated as UTF-8. Writing the bytes needs no second scan.
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn write_cell<const L: u8>(
        &self,
        field: crate::Field,
        writer: &mut crate::RowWriter<'_, L>,
    ) -> Result<()> {
        if field.kind != Kind::Text {
            return Err(Error::SchemaMismatch);
        }
        let bytes = &self.bytes[..usize::from(self.len)];
        #[cfg(feature = "compact")]
        if L == crate::layout::COMPACT {
            field.check_value(bytes.len(), writer.limits)?;
            return writer.variable(field, u64::from(self.len), bytes);
        }
        writer.payload(field, 2, bytes)
    }

    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Text(self.as_str()))
    }
    fn from_value(value: Value<'de>) -> Result<Self> {
        Self::new(<&str>::from_value(value)?)
    }
}
