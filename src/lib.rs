//! Binary layouts for typed record batches.
#![cfg_attr(feature = "derive", doc = include_str!("../docs/api.md"))]

mod bounded;
mod error;
pub use bounded::BoundedText;
#[cfg(feature = "delta")]
mod delta;
#[cfg(feature = "delta")]
pub use delta::{Delta, Snapshot};
mod layout;
pub use layout::{
    decode, decode_compatible, decode_compatible_with_limits, decode_with_limits, Goal, Layout,
};
mod record;
mod slot;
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
    ($(#[$attr:meta])* $name:ident, $id:literal) => {
        $(#[$attr])*
        pub struct $name;

        impl $name {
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
                let result = wire::encode::<R, $id>(rows, out, limits);
                if result.is_err() {
                    out.clear();
                }
                result
            }

            /// Read a complete frame. Borrowed fields point into the input.
            pub fn decode<'a, R: Record<'a>>(data: &'a [u8]) -> Result<Vec<R>> {
                Self::decode_with_limits(data, Limits::default())
            }

            /// Read a complete frame under explicit limits.
            pub fn decode_with_limits<'a, R: Record<'a>>(
                data: &'a [u8], limits: Limits,
            ) -> Result<Vec<R>> {
                wire::decode::<R, $id>(data, limits)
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
                let result = wire::read_batch::<R, $id, true>(data, limits, R::SCHEMA, rows);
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
    General, 1
);
#[cfg(feature = "fixed")]
mod fixed;
#[cfg(feature = "fixed")]
pub use fixed::FixedIndex;
#[cfg(feature = "fixed")]
codec!(
    /// Row-oriented slots with explicit lengths and checked zero padding.
    Fixed, 2
);
#[cfg(feature = "compact")]
mod compact;
#[cfg(feature = "compact")]
codec!(
    /// Canonical variable-length integers and lengths in row order.
    Compact, 4
);
#[cfg(feature = "columnar")]
mod columnar;
#[cfg(feature = "columnar")]
pub use columnar::{Column, Columns};
#[cfg(feature = "columnar")]
codec!(
    /// One region per field for scanning individual columns.
    Columnar, 3
);
