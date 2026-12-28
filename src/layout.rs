use crate::{Error, Limits, Record, Result};

pub(crate) const GENERAL: u8 = Layout::General as u8;
pub(crate) const FIXED: u8 = Layout::Fixed as u8;
pub(crate) const COLUMNAR: u8 = Layout::Columnar as u8;
pub(crate) const COMPACT: u8 = Layout::Compact as u8;

// Keep the feature gates for all runtime operations together. A statically
// selected codec still instantiates only the requested implementation.
macro_rules! dispatch {
    ($layout:expr, $method:ident, $ty:ty, $($arg:expr),+) => {
        match $layout {
            Layout::General => crate::General::$method::<$ty>($($arg),+),
            #[cfg(feature = "fixed")]
            Layout::Fixed => crate::Fixed::$method::<$ty>($($arg),+),
            #[cfg(feature = "columnar")]
            Layout::Columnar => crate::Columnar::$method::<$ty>($($arg),+),
            #[cfg(feature = "compact")]
            Layout::Compact => crate::Compact::$method::<$ty>($($arg),+),
            #[cfg(not(all(feature = "fixed", feature = "columnar", feature = "compact")))]
            other => Err(Error::UnsupportedLayout(other as u8)),
        }
    }
}

/// Layout IDs in the wire protocol. A build can recognize a disabled layout.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[repr(u8)]
pub enum Layout {
    General = 1,
    Fixed = 2,
    Columnar = 3,
    Compact = 4,
}
/// Select an implementation once per batch, based on its intended use.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub enum Goal {
    /// Prefer the schema's declared layout and otherwise use General.
    #[default]
    Default,
    /// Prefer contiguous per-field storage.
    Scan,
    /// Prefer variable-length integers. This is a hint, not a size guarantee.
    Size,
    /// Prefer fixed-size records where every variable field has a bound.
    FixedWidth,
}

impl Layout {
    /// Whether this implementation is available in the current build.
    pub const fn enabled(self) -> bool {
        match self {
            Self::General => true,
            Self::Fixed => cfg!(feature = "fixed"),
            Self::Columnar => cfg!(feature = "columnar"),
            Self::Compact => cfg!(feature = "compact"),
        }
    }

    /// Identify a frame by its prefix. This does not validate the payload.
    pub fn peek(data: &[u8]) -> Result<Self> {
        if data.len() < 5 {
            return Err(Error::Truncated);
        }
        if &data[..4] != b"CSF1" {
            return Err(Error::Magic);
        }
        match data[4] {
            GENERAL => Ok(Self::General),
            FIXED => Ok(Self::Fixed),
            COLUMNAR => Ok(Self::Columnar),
            COMPACT => Ok(Self::Compact),
            id => Err(Error::UnsupportedLayout(id)),
        }
    }

    /// Choose a mutually supported layout for R. After a preference, try
    /// General, then the remaining peer choices in the given order.
    pub fn select<'a, R: Record<'a>>(goal: Goal, peer: &[Self]) -> Result<Self> {
        R::VALIDATION?;
        let preferred = match goal {
            Goal::Default => R::PREFERRED,
            Goal::Scan => Self::Columnar,
            Goal::Size => Self::Compact,
            Goal::FixedWidth => Self::Fixed,
        };
        let usable = |layout: Self| {
            layout.enabled() && (layout != Self::Fixed || const { R::SCHEMA.fixed_width().is_ok() })
        };
        for layout in [preferred, Self::General] {
            if peer.contains(&layout) && usable(layout) {
                return Ok(layout);
            }
        }
        peer.iter()
            .copied()
            .find(|&l| usable(l))
            .ok_or(Error::NoCommonLayout)
    }

    /// Encode with the selected layout.
    pub fn encode<'a, R: Record<'a>>(self, rows: &[R]) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        self.encode_into(rows, &mut out, Limits::default())?;
        Ok(out)
    }

    #[cfg(feature = "delta")]
    pub(crate) fn snapshot<'a, R: Record<'a>>(
        self,
        rows: &[R],
        out: &mut Vec<u8>,
        limits: Limits,
        prefix: &[u8; 20],
    ) -> Result<()> {
        dispatch!(self, snapshot, R, rows, out, limits, prefix)
    }
    /// Replace an output buffer. A failed write leaves the buffer empty.
    pub fn encode_into<'a, R: Record<'a>>(
        self,
        rows: &[R],
        out: &mut Vec<u8>,
        limits: Limits,
    ) -> Result<()> {
        // A disabled codec returns before the writer gets a chance to clear.
        let result = dispatch!(self, encode_into_with_limits, R, rows, out, limits);
        if result.is_err() {
            out.clear();
        }
        result
    }
}

/// Inspect one record at a time. Use [`crate::Rows::finish`] to check any unread tail.
pub fn rows<'a, R: Record<'a>>(data: &'a [u8]) -> Result<crate::Rows<'a, R>> {
    rows_with_limits(data, Limits::default())
}

/// Limit the whole frame and the storage required to construct a single record.
pub fn rows_with_limits<'a, R: Record<'a>>(
    data: &'a [u8],
    limits: Limits,
) -> Result<crate::Rows<'a, R>> {
    dispatch!(Layout::peek(data)?, rows, R, data, limits)
}

/// Dispatch once from the layout ID and check the complete typed frame.
pub fn decode<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Vec<R>> {
    decode_with_limits(data, Limits::default())
}

/// Automatically decode a frame using explicit resource limits.
pub fn decode_with_limits<'a, R: Record<'a>>(data: &'a [u8], limits: Limits) -> Result<Vec<R>> {
    dispatch!(Layout::peek(data)?, decode_with_limits, R, data, limits)
}

/// Decode exactly one record after identifying the frame's layout.
pub fn decode_one<'a, R: Record<'a>>(data: &'a [u8]) -> Result<R> {
    decode_one_with_limits(data, Limits::default())
}

/// Decode exactly one record under explicit limits, rejecting empty or larger batches.
pub fn decode_one_with_limits<'a, R: Record<'a>>(data: &'a [u8], limits: Limits) -> Result<R> {
    dispatch!(Layout::peek(data)?, decode_one_with_limits, R, data, limits)
}

/// Refresh an existing batch after inspecting the layout ID. An error clears the destination.
pub fn decode_into<'a, R: Record<'a>>(data: &'a [u8], rows: &mut Vec<R>) -> Result<()> {
    decode_into_with_limits(data, rows, Limits::default())
}

/// Refresh from a negotiated layout under explicit limits.
pub fn decode_into_with_limits<'a, R: Record<'a>>(
    data: &'a [u8],
    rows: &mut Vec<R>,
    limits: Limits,
) -> Result<()> {
    let result = Layout::peek(data)
        .and_then(|layout| dispatch!(layout, decode_into_with_limits, R, data, rows, limits));
    if result.is_err() {
        rows.clear()
    }
    result
}

/// Accept an earlier version only when it is an exact descriptor prefix and
/// every additional field accepts omission. Strict decoding is the default.
pub fn decode_compatible<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Vec<R>> {
    decode_compatible_with_limits(data, Limits::default())
}

/// Upgrade an append-only schema under explicit resource limits.
pub fn decode_compatible_with_limits<'a, R: Record<'a>>(
    data: &'a [u8],
    limits: Limits,
) -> Result<Vec<R>> {
    let layout = Layout::peek(data)?;
    let hdr = data.get(..crate::wire::HEADER).ok_or(Error::Truncated)?;
    let count = u16::from_le_bytes(hdr[6..8].try_into().unwrap()) as usize;
    let version = u32::from_le_bytes(hdr[12..16].try_into().unwrap());
    let mut source = R::SCHEMA;
    if version == source.version {
        return decode_with_limits(data, limits);
    }
    if version == 0
        || version > source.version
        || count == 0
        || count > source.fields.len()
        || source.fields[count..]
            .iter()
            .any(|field| field.mode != crate::Mode::Optional)
    {
        return Err(Error::SchemaMismatch);
    }
    source.fields = &source.fields[..count];
    source.version = version;
    dispatch!(layout, decode_as, R, data, limits, source)
}
