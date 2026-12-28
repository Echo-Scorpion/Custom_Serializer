//! Binary layouts for typed record batches.
#![cfg_attr(feature = "derive", doc = include_str!("../docs/api.md"))]

#[cfg(feature = "bindings")]
mod bindings;
mod bounded;
#[cfg(feature = "bindings")]
pub use bindings::{Bindings, Cells, Template};
mod error;
pub use bounded::BoundedText;
#[cfg(feature = "delta")]
mod delta;
#[cfg(feature = "delta")]
pub use delta::{Checkpoint, Delta, PendingRefresh, PreparedSnapshot, Refresh, Snapshot};
#[cfg(all(feature = "bindings", feature = "delta"))]
pub use delta::{FrameSnapshot, PendingFrame};
mod layout;
pub use layout::{
    decode, decode_compatible, decode_compatible_with_limits, decode_into, decode_into_with_limits,
    decode_one, decode_one_with_limits, decode_with_limits, rows, rows_with_limits, Goal, Layout,
};
mod record;
mod rows;
#[cfg(feature = "delta")]
pub use rows::PreparedDelta;
pub use rows::{FrameRows, PreparedBatch, RowIndex, RowSegment, RowSelection, Rows};
#[cfg(feature = "serde")]
mod serde_support;
mod slot;
mod stream;
pub use stream::FrameReader;
mod wire;
#[doc(hidden)]
pub use wire::{RowReader, RowWriter};

#[cfg(feature = "derive")]
pub use custom_serializer_derive::Record;
pub use error::{Error, Result};
pub use record::{Adapter, Field, Kind, Mode, Presence, Record, Schema, Value, Wire};

mod limits;
pub use limits::Limits;

macro_rules! codec {
    ($(#[$attr:meta])* $name:ident) => {
        $(#[$attr])*
        pub struct $name;

        impl $name {
            pub(crate) fn rows<'a, R: Record<'a>>(
                data: &'a [u8], limits: Limits,
            ) -> Result<Rows<'a, R>> {
                Rows::open::<{ Layout::$name as u8 }>(data, limits)
            }

            /// Allocate and encode a batch with default resource limits.
            pub fn encode<'a, R: Record<'a>>(rows: &[R]) -> Result<Vec<u8>> {
                let mut out = Vec::new();
                Self::encode_into(rows, &mut out)?;
                Ok(out)
            }

            /// Replace a buffer while retaining its capacity. Errors leave it empty.
            pub fn encode_into<'a, R: Record<'a>>(rows: &[R], out: &mut Vec<u8>) -> Result<()> {
                Self::encode_into_with_limits(rows, out, Limits::default())
            }

            /// Encode into a reusable destination with explicit resource limits.
            pub fn encode_into_with_limits<'a, R: Record<'a>>(
                rows: &[R], out: &mut Vec<u8>, limits: Limits,
            ) -> Result<()> {
                out.clear();
                let result = wire::encode::<R, { Layout::$name as u8 }, 0>(rows, out, limits, &[]);
                if result.is_err() {
                    out.clear();
                }
                result
            }

            #[cfg(feature = "delta")]
            pub(crate) fn snapshot<'a, R: Record<'a>>(
                rows: &[R], out: &mut Vec<u8>, limits: Limits, prefix: &[u8; 20],
            ) -> Result<()> {
                wire::encode::<R, { Layout::$name as u8 }, 20>(rows, out, limits, prefix)
            }

            /// Decode a frame containing exactly one record without building
            /// a result vector. Borrowed fields point into the input.
            pub fn decode_one<'a, R: Record<'a>>(data: &'a [u8]) -> Result<R> {
                Self::decode_one_with_limits(data, Limits::default())
            }

            /// Decode exactly one record under explicit resource limits.
            pub fn decode_one_with_limits<'a, R: Record<'a>>(
                data: &'a [u8], limits: Limits,
            ) -> Result<R> {
                wire::decode_one::<R, { Layout::$name as u8 }>(data, limits)
            }

            /// Read a complete frame. Borrowed fields point into the input.
            pub fn decode<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Vec<R>> {
                Self::decode_with_limits(data, Limits::default())
            }

            /// Read a complete frame under explicit limits.
            pub fn decode_with_limits<'a, R: Record<'a>>(
                data: &'a [u8], limits: Limits,
            ) -> Result<Vec<R>> {
                wire::decode::<R, { Layout::$name as u8 }>(data, limits)
            }

            pub(crate) fn decode_as<'a, R: Record<'a>>(
                data: &'a [u8], limits: Limits, source: Schema,
            ) -> Result<Vec<R>> {
                wire::decode_as::<R, { Layout::$name as u8 }>(data, limits, source)
            }

            /// Refresh a batch, retaining row capacity and reusable owned fields.
            /// An error leaves the destination empty. For atomic changes use a snapshot.
            pub fn decode_into<'a, R: Record<'a>>(data: &'a [u8], rows: &mut Vec<R>) -> Result<()> {
                Self::decode_into_with_limits(data, rows, Limits::default())
            }

            /// Refresh an existing batch under explicit resource limits.
            pub fn decode_into_with_limits<'a, R: Record<'a>>(
                data: &'a [u8], rows: &mut Vec<R>, limits: Limits,
            ) -> Result<()> {
                let result = wire::read_batch::<R, { Layout::$name as u8 }, true>(data, limits, R::SCHEMA, rows);
                if result.is_err() {
                    rows.clear();
                }
                result
            }
        }
    };
}
codec!(
    /// Length-prefixed values in row order.
    General
);
#[cfg(feature = "fixed")]
mod fixed;
#[cfg(feature = "fixed")]
pub use fixed::FixedIndex;
#[cfg(feature = "fixed")]
codec!(
    /// Row-oriented slots with explicit lengths and checked zero padding.
    Fixed
);
#[cfg(feature = "compact")]
mod compact;
#[cfg(feature = "compact")]
codec!(
    /// Canonical variable-length integers and lengths in row order.
    Compact
);
#[cfg(feature = "columnar")]
mod columnar;
#[cfg(feature = "columnar")]
pub use columnar::{Column, Columns};
#[cfg(feature = "columnar")]
codec!(
    /// One region per field for scanning individual columns.
    Columnar
);

// These layouts only need one pass over the input. Columnar visits each
// field separately and intentionally keeps its slice-based interface.
macro_rules! projected_rows {
    ($name:ident) => {
        impl $name {
            /// Encode a one-pass projection without collecting a second page of records.
            /// The iterator must know the exact record count.
            pub fn encode_iter<'a, R: Record<'a>>(
                rows: impl ExactSizeIterator<Item = R>,
            ) -> Result<Vec<u8>> {
                let mut buffer = Vec::new();
                Self::encode_iter_into(rows, &mut buffer)?;
                Ok(buffer)
            }

            /// Refresh a buffer using an iterator with a known length.
            pub fn encode_iter_into<'a, R: Record<'a>>(
                rows: impl ExactSizeIterator<Item = R>,
                out: &mut Vec<u8>,
            ) -> Result<()> {
                Self::encode_iter_into_with_limits(rows, out, Limits::default())
            }

            /// Apply frame limits to a projection. A failed write clears the output.
            pub fn encode_iter_into_with_limits<'a, R: Record<'a>>(
                rows: impl ExactSizeIterator<Item = R>,
                out: &mut Vec<u8>,
                limits: Limits,
            ) -> Result<()> {
                Self::try_encode_iter_into_with_limits(rows.map(Ok), out, limits)
            }

            /// Encode fallible conversions in one pass. The first error is returned
            /// unchanged. The error type must also accept codec errors.
            pub fn try_encode_iter<'a, R: Record<'a>, E: From<Error>>(
                rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
            ) -> core::result::Result<Vec<u8>, E> {
                let mut buffer = Vec::new();
                Self::try_encode_iter_into(rows, &mut buffer)?;
                Ok(buffer)
            }

            /// Replace a buffer with a fallible projection. Errors leave it empty.
            pub fn try_encode_iter_into<'a, R: Record<'a>, E: From<Error>>(
                rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
                out: &mut Vec<u8>,
            ) -> core::result::Result<(), E> {
                Self::try_encode_iter_into_with_limits(rows, out, Limits::default())
            }

            /// Apply explicit limits before consuming a fallible projection.
            /// A conversion or codec error clears all partial output.
            pub fn try_encode_iter_into_with_limits<'a, R: Record<'a>, E: From<Error>>(
                rows: impl ExactSizeIterator<Item = core::result::Result<R, E>>,
                out: &mut Vec<u8>,
                limits: Limits,
            ) -> core::result::Result<(), E> {
                out.clear();
                let result = wire::encode_iter::<R, E, { Layout::$name as u8 }>(rows, out, limits);
                if result.is_err() {
                    out.clear();
                }
                result
            }
        }
    };
}
projected_rows!(General);
#[cfg(feature = "fixed")]
projected_rows!(Fixed);
#[cfg(feature = "compact")]
projected_rows!(Compact);
