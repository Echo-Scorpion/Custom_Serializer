use core::fmt;

/// A failure to encode or validate a frame.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// A signature or protocol version is unknown.
    Magic,
    /// The frame ends before the expected value.
    Truncated,
    /// Bytes, flags, or a field value violate the wire format.
    Invalid(&'static str),
    /// A configured resource limit was exceeded.
    Limit(&'static str),
    /// The declared schema and the requested type disagree.
    SchemaMismatch,
    /// The layout requested by the reader differs from the actual layout.
    LayoutMismatch,
    /// The layout is unknown or disabled at compile time.
    UnsupportedLayout(u8),
    /// A length cannot be represented or an allocation failed.
    Capacity,
    /// Peer and local build do not share a layout suitable for this schema.
    NoCommonLayout,
    /// The stream, base revision, next revision or row count does not match.
    SnapshotMismatch,
}

/// Result returned by the public codec interfaces.
pub type Result<T> = core::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, fmt: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SnapshotMismatch => fmt.write_str("snapshot mismatch"),
            Self::NoCommonLayout => fmt.write_str("no common layout"),
            Self::Magic => fmt.write_str("unknown frame signature or version"),
            Self::Truncated => fmt.write_str("truncated frame"),
            Self::Invalid(reason) => write!(fmt, "invalid {reason}"),
            Self::Limit(name) => write!(fmt, "{name} limit exceeded"),
            Self::SchemaMismatch => fmt.write_str("schema mismatch"),
            Self::LayoutMismatch => fmt.write_str("layout mismatch"),
            Self::UnsupportedLayout(id) => write!(fmt, "unsupported layout {id}"),
            Self::Capacity => fmt.write_str("insufficient capacity"),
        }
    }
}
impl std::error::Error for Error {}

impl From<std::collections::TryReserveError> for Error {
    fn from(_: std::collections::TryReserveError) -> Self {
        Self::Capacity
    }
}
