use crate::{Error, General, Limits, Record, Result};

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
            1 => Ok(Self::General),
            2 => Ok(Self::Fixed),
            3 => Ok(Self::Columnar),
            4 => Ok(Self::Compact),
            id => Err(Error::UnsupportedLayout(id)),
        }
    }

    /// Choose a mutually supported layout for R. After a preference, try
    /// General, then the remaining peer choices in the given order.
    pub fn select<'a, R: Record<'a>>(goal: Goal, peer: &[Self]) -> Result<Self> {
        R::SCHEMA.validate()?;
        let preferred = match goal {
            Goal::Default => R::PREFERRED,
            Goal::Scan => Self::Columnar,
            Goal::Size => Self::Compact,
            Goal::FixedWidth => Self::Fixed,
        };
        let usable = |layout: Self| {
            layout.enabled() && (layout != Self::Fixed || R::SCHEMA.fixed_width().is_ok())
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
    /// Replace an output buffer. A failed write leaves the buffer empty.
    pub fn encode_into<'a, R: Record<'a>>(
        self,
        rows: &[R],
        out: &mut Vec<u8>,
        limits: Limits,
    ) -> Result<()> {
        match self {
            Self::General => General::encode_into_with_limits(rows, out, limits),
            #[cfg(feature = "fixed")]
            Self::Fixed => crate::Fixed::encode_into_with_limits(rows, out, limits),
            #[cfg(feature = "columnar")]
            Self::Columnar => crate::Columnar::encode_into_with_limits(rows, out, limits),
            #[cfg(feature = "compact")]
            Self::Compact => crate::Compact::encode_into_with_limits(rows, out, limits),
            #[cfg(not(all(feature = "fixed", feature = "columnar", feature = "compact")))]
            other => {
                out.clear();
                Err(Error::UnsupportedLayout(other as u8))
            }
        }
    }
}

/// Dispatch once from the layout ID and check the complete typed frame.
pub fn decode<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Vec<R>> {
    decode_with_limits(data, Limits::default())
}

/// Automatically decode a frame using explicit resource limits.
pub fn decode_with_limits<'a, R: Record<'a>>(data: &'a [u8], limits: Limits) -> Result<Vec<R>> {
    match Layout::peek(data)? {
        Layout::General => General::decode_with_limits(data, limits),
        #[cfg(feature = "fixed")]
        Layout::Fixed => crate::Fixed::decode_with_limits(data, limits),
        #[cfg(feature = "columnar")]
        Layout::Columnar => crate::Columnar::decode_with_limits(data, limits),
        #[cfg(feature = "compact")]
        Layout::Compact => crate::Compact::decode_with_limits(data, limits),
        #[cfg(not(all(feature = "fixed", feature = "columnar", feature = "compact")))]
        other => Err(Error::UnsupportedLayout(other as u8)),
    }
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
    match layout {
        Layout::General => crate::wire::decode_as::<R, 1>(data, limits, source),
        #[cfg(feature = "fixed")]
        Layout::Fixed => crate::wire::decode_as::<R, 2>(data, limits, source),
        #[cfg(feature = "columnar")]
        Layout::Columnar => crate::wire::decode_as::<R, 3>(data, limits, source),
        #[cfg(feature = "compact")]
        Layout::Compact => crate::wire::decode_as::<R, 4>(data, limits, source),
        #[cfg(not(all(feature = "fixed", feature = "columnar", feature = "compact")))]
        other => Err(Error::UnsupportedLayout(other as u8)),
    }
}
