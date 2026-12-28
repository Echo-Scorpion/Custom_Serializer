use crate::{Error, Result};

/// The primitive representation used on the wire.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    U8 = 1,
    U16 = 2,
    U32 = 3,
    U64 = 4,
    I8 = 5,
    I16 = 6,
    I32 = 7,
    I64 = 8,
    F32 = 9,
    F64 = 10,
    Bool = 11,
    Text = 12,
    Bytes = 13,
}

/// A value accessed by a reader or a writer. Text borrows the input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value<'a> {
    U8(u8),
    U16(u16),
    U32(u32),
    U64(u64),
    I8(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Text(&'a str),
    Bytes(&'a [u8]),
    Null,
    Missing,
}

impl Value<'_> {
    /// Equality for change discovery. Signed zeroes differ and a non-finite
    /// number always counts as a change so encoding will reject it.
    // In derived records the variant of each field is usually constant.
    // Inline these comparisons so the optimizer can remove the enum dispatch
    // instead of constructing two Values for a separate PartialEq call.
    #[cfg_attr(not(debug_assertions), inline(always))]
    pub fn wire_eq(self, other: Self) -> bool {
        match (self, other) {
            (Self::F32(x), Self::F32(y)) => x.to_bits() == y.to_bits() && x.is_finite(),
            (Self::F64(x), Self::F64(y)) => x.to_bits() == y.to_bits() && x.is_finite(),
            (Self::U8(x), Self::U8(y)) => x == y,
            (Self::U16(x), Self::U16(y)) => x == y,
            (Self::U32(x), Self::U32(y)) => x == y,
            (Self::U64(x), Self::U64(y)) => x == y,
            (Self::I8(x), Self::I8(y)) => x == y,
            (Self::I16(x), Self::I16(y)) => x == y,
            (Self::I32(x), Self::I32(y)) => x == y,
            (Self::I64(x), Self::I64(y)) => x == y,
            (Self::Bool(x), Self::Bool(y)) => x == y,
            (Self::Text(x), Self::Text(y)) => crate::wire::equal_bytes(x.as_bytes(), y.as_bytes()),
            (Self::Bytes(x), Self::Bytes(y)) => crate::wire::equal_bytes(x, y),
            (Self::Null, Self::Null) | (Self::Missing, Self::Missing) => true,
            _ => false,
        }
    }
}

/// A stable field identifier and its physical representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Field {
    pub id: u16,
    pub kind: Kind,
    pub mode: Mode,
    pub max_len: u32,
    pub tag: u32,
}

/// Describes one version of a record in increasing field-ID order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Schema {
    pub id: u32,
    pub version: u32,
    pub fields: &'static [Field],
}

/// Specify the wire representation at a field site. This works for types from
/// other crates without implementing a foreign trait for a foreign type.
/// Use a distinct nonzero tag for each custom interpretation of a primitive.
pub trait Adapter<'de, T> {
    const KIND: Kind;
    const MODE: Mode = Mode::Required;
    const MAX_LEN: u32 = 0;
    const TAG: u32;
    fn as_value(input: &T) -> Result<Value<'_>>;
    fn from_value(value: Value<'de>) -> Result<T>;
    #[doc(hidden)]
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn write_cell<const L: u8>(
        value: &T,
        field: Field,
        writer: &mut crate::RowWriter<'_, L>,
    ) -> Result<()> {
        writer.cell(field, Self::as_value(value)?)
    }
    /// Replace a value during a refresh. Adapters may reuse owned storage.
    fn update(target: &mut T, value: Value<'de>) -> Result<()> {
        *target = Self::from_value(value)?;
        Ok(())
    }
}

/// Conversion between one Rust value and its wire representation.
pub trait Wire<'de>: Sized {
    const KIND: Kind;
    const MODE: Mode = Mode::Required;
    const MAX_LEN: u32 = 0;
    const TAG: u32 = 0;
    // A type with a primitive spelling may still be a custom Wire.
    #[doc(hidden)]
    const BUILTIN_SCALAR: bool = false;
    fn as_value(&self) -> Result<Value<'_>>;
    fn from_value(value: Value<'de>) -> Result<Self>;
    #[doc(hidden)]
    #[cfg_attr(not(debug_assertions), inline(always))]
    fn write_cell<const L: u8>(
        &self,
        field: Field,
        writer: &mut crate::RowWriter<'_, L>,
    ) -> Result<()> {
        writer.cell(field, self.as_value()?)
    }
    /// Replace a value during a refresh. Owned containers can keep their storage.
    #[inline]
    fn update(&mut self, value: Value<'de>) -> Result<()> {
        *self = Self::from_value(value)?;
        Ok(())
    }
}

impl<'de> Wire<'de> for String {
    const KIND: Kind = Kind::Text;
    #[inline]
    fn update(&mut self, value: Value<'de>) -> Result<()> {
        <&str>::from_value(value)?.clone_into(self);
        Ok(())
    }
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Text(self))
    }
    #[inline]
    fn from_value(value: Value<'de>) -> Result<Self> {
        if let Value::Text(s) = value {
            Ok(s.to_owned())
        } else {
            Err(Error::SchemaMismatch)
        }
    }
}
/// A value may be omitted entirely, explicitly cleared or supplied.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Presence<T> {
    #[default]
    Missing,
    Null,
    Value(T),
}

impl<T> Presence<T> {
    /// True only for an omitted field. Suitable for Serde's skip_serializing_if.
    pub const fn is_missing(&self) -> bool {
        matches!(self, Self::Missing)
    }
}

/// The null and omission rules in a field descriptor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Mode {
    Required = 0,
    Nullable = 1,
    Optional = 2,
}

macro_rules! primitive {
    ($ty:ty, $k:ident) => {
        impl<'de> Wire<'de> for $ty {
            const KIND: Kind = Kind::$k;
            const BUILTIN_SCALAR: bool = true;
            #[inline]
            fn as_value(&self) -> Result<Value<'_>> {
                Ok(Value::$k(*self))
            }
            #[inline]
            fn from_value(value: Value<'de>) -> Result<Self> {
                if let Value::$k(x) = value {
                    Ok(x)
                } else {
                    Err(Error::SchemaMismatch)
                }
            }
        }
    };
}
primitive!(u8, U8);
primitive!(u16, U16);
primitive!(u32, U32);
primitive!(u64, U64);
primitive!(i8, I8);
primitive!(i16, I16);
primitive!(i32, I32);
primitive!(i64, I64);
primitive!(f32, F32);
primitive!(f64, F64);
primitive!(bool, Bool);

impl<'de> Wire<'de> for &'de str {
    const KIND: Kind = Kind::Text;
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Text(self))
    }
    #[inline]
    fn from_value(value: Value<'de>) -> Result<Self> {
        if let Value::Text(s) = value {
            Ok(s)
        } else {
            Err(Error::SchemaMismatch)
        }
    }
}
impl<'de> Wire<'de> for &'de [u8] {
    const KIND: Kind = Kind::Bytes;
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Bytes(self))
    }
    #[inline]
    fn from_value(value: Value<'de>) -> Result<Self> {
        if let Value::Bytes(v) = value {
            Ok(v)
        } else {
            Err(Error::SchemaMismatch)
        }
    }
}
impl<'de> Wire<'de> for Vec<u8> {
    #[inline]
    fn update(&mut self, value: Value<'de>) -> Result<()> {
        <&[u8]>::from_value(value)?.clone_into(self);
        Ok(())
    }
    const KIND: Kind = Kind::Bytes;
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Bytes(self))
    }
    #[inline]
    fn from_value(value: Value<'de>) -> Result<Self> {
        <&[u8] as Wire>::from_value(value).map(<[u8]>::to_vec)
    }
}
impl<'de, T: Wire<'de>> Wire<'de> for Option<T> {
    #[inline]
    fn update(&mut self, value: Value<'de>) -> Result<()> {
        match (self, value) {
            (slot, Value::Null) => *slot = None,
            (Some(current), v) => current.update(v)?,
            (slot, v) => *slot = Self::from_value(v)?,
        }
        Ok(())
    }
    const KIND: Kind = T::KIND;
    const MAX_LEN: u32 = T::MAX_LEN;
    const TAG: u32 = T::TAG;
    const MODE: Mode = {
        assert!(matches!(T::MODE, Mode::Required), "nested optional field");
        Mode::Nullable
    };
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        match self {
            Some(t) => t.as_value(),
            None => Ok(Value::Null),
        }
    }
    #[inline]
    fn from_value(v: Value<'de>) -> Result<Self> {
        if v == Value::Null {
            Ok(None)
        } else {
            T::from_value(v).map(Some)
        }
    }
}
impl<'de, T: Wire<'de>> Wire<'de> for Presence<T> {
    #[inline]
    fn update(&mut self, value: Value<'de>) -> Result<()> {
        match (self, value) {
            (slot, Value::Null) => *slot = Self::Null,
            (slot, Value::Missing) => *slot = Self::Missing,
            (Self::Value(current), v) => current.update(v)?,
            (slot, v) => *slot = Self::from_value(v)?,
        }
        Ok(())
    }
    const KIND: Kind = T::KIND;
    const MAX_LEN: u32 = T::MAX_LEN;
    const TAG: u32 = T::TAG;
    const MODE: Mode = {
        assert!(matches!(T::MODE, Mode::Required), "nested optional field");
        Mode::Optional
    };
    #[inline]
    fn as_value(&self) -> Result<Value<'_>> {
        match self {
            Self::Missing => Ok(Value::Missing),
            Self::Null => Ok(Value::Null),
            Self::Value(t) => t.as_value(),
        }
    }
    #[inline]
    fn from_value(v: Value<'de>) -> Result<Self> {
        match v {
            Value::Missing => Ok(Self::Missing),
            Value::Null => Ok(Self::Null),
            _ => T::from_value(v).map(Self::Value),
        }
    }
}

/// A row that can be accessed and constructed in increasing field-ID order.
pub trait Record<'de>: Sized {
    const SCHEMA: Schema;
    /// Client names in increasing field-ID order. These names are metadata
    /// for binding generation and never enter a frame. Manual implementations
    /// may omit them when client generation is unnecessary.
    const FIELD_NAMES: &'static [&'static str] = &[];
    /// Precomputed descriptors from the derive macro. Manual implementations
    /// can use the generated-on-demand default.
    #[doc(hidden)]
    const FIELD_BYTES: &'static [[u8; 12]] = &[];
    #[doc(hidden)]
    const VALIDATION: Result<()> = Self::SCHEMA.validate();

    /// Layout preference used for automatic selection.
    const PREFERRED: crate::Layout = crate::Layout::General;
    fn field(&self, index: usize) -> Result<Value<'_>>;

    /// Compare field representations in ID order, stopping at the first
    /// change. This does not validate bounds or business constraints.
    fn wire_eq(&self, other: &Self) -> Result<bool> {
        for i in 0..Self::SCHEMA.fields.len() {
            if !self.field(i)?.wire_eq(other.field(i)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Visit cells in descriptor order. Derived records unroll this loop.
    #[doc(hidden)]
    fn visit<const L: u8>(&self, writer: &mut crate::RowWriter<'_, L>) -> Result<()> {
        for i in 0..Self::SCHEMA.fields.len() {
            writer.cell(Self::SCHEMA.fields[i], self.field(i)?)?;
        }
        Ok(())
    }

    /// Called only for a complete fixed-width block of built-in primitives.
    #[doc(hidden)]
    fn fill_block(&self, _out: &mut crate::ScalarBlock<'_>) -> Result<()> {
        Err(Error::SchemaMismatch)
    }

    /// Write a slice of required primitives, or return false without any
    /// effects to use the ordinary per-record visitor.
    #[doc(hidden)]
    #[inline]
    fn try_visit_slice<const L: u8>(
        _rows: &[Self],
        _writer: &mut crate::RowWriter<'_, L>,
    ) -> Result<bool> {
        Ok(false)
    }

    /// Select the field once for a full column.
    #[doc(hidden)]
    fn visit_column<const L: u8>(
        rows: &[Self],
        index: usize,
        writer: &mut crate::RowWriter<'_, L>,
    ) -> Result<()> {
        for row in rows {
            writer.cell(Self::SCHEMA.fields[index], row.field(index)?)?;
        }
        Ok(())
    }
    /// Replace an existing row, optionally reusing field storage.
    #[doc(hidden)]
    fn read_into<const L: u8>(&mut self, reader: &mut crate::RowReader<'_, 'de, L>) -> Result<()> {
        *self = Self::read(reader)?;
        Ok(())
    }
    fn read<const L: u8>(reader: &mut crate::RowReader<'_, 'de, L>) -> Result<Self>;
}
impl Kind {
    /// Byte width of a scalar in the uncompressed layouts.
    pub const fn width(self) -> Option<usize> {
        match self {
            Self::Text | Self::Bytes => None,
            Self::U8 | Self::I8 | Self::Bool => Some(1),
            Self::U16 | Self::I16 => Some(2),
            Self::U32 | Self::I32 | Self::F32 => Some(4),
            Self::U64 | Self::I64 | Self::F64 => Some(8),
        }
    }
}

impl Field {
    /// Canonical twelve-byte descriptor used by the version-one format.
    pub const fn descriptor(self) -> [u8; 12] {
        let id = self.id.to_le_bytes();
        let length = self.max_len.to_le_bytes();
        let tag = self.tag.to_le_bytes();
        [
            id[0],
            id[1],
            self.kind as u8,
            self.mode as u8,
            length[0],
            length[1],
            length[2],
            length[3],
            tag[0],
            tag[1],
            tag[2],
            tag[3],
        ]
    }

    #[inline]
    pub(crate) fn check_value(self, n: usize, limits: crate::Limits) -> Result<()> {
        limits.field_value(n, self.max_len)
    }

    pub(crate) const fn slot(self) -> Result<usize> {
        if let Some(w) = self.kind.width() {
            return Ok(w);
        }
        if self.max_len == 0 {
            return Err(Error::Invalid("unbounded fixed field"));
        }
        match 4usize.checked_add(self.max_len as usize) {
            Some(n) => Ok(n),
            None => Err(Error::Capacity),
        }
    }
}

impl Schema {
    /// Validate stable IDs, field ordering and scalar bounds.
    pub const fn validate(self) -> Result<()> {
        Self::check_fields(self.id, self.version, self.fields)
    }

    pub(crate) const fn check_fields(id: u32, version: u32, fields: &[Field]) -> Result<()> {
        if id == 0 || version == 0 || fields.is_empty() || fields.len() > u16::MAX as usize {
            return Err(Error::Invalid("schema"));
        }
        let mut last = 0;
        let mut i = 0;
        while i < fields.len() {
            let field = fields[i];
            i += 1;
            if field.id <= last || (field.max_len > 0 && field.kind.width().is_some()) {
                return Err(Error::Invalid("field descriptor"));
            }
            last = field.id;
        }
        Ok(())
    }
    /// Width of one row with padding and optional tags. Fails for unbounded text or bytes.
    pub const fn fixed_width(self) -> Result<usize> {
        if let Err(e) = self.validate() {
            return Err(e);
        }
        let mut width = 0usize;
        let mut i = 0;
        while i < self.fields.len() {
            let field = self.fields[i];
            let slot = match field.slot() {
                Ok(slot) => slot,
                Err(e) => return Err(e),
            };
            let tag = if matches!(field.mode, Mode::Required) {
                0
            } else {
                1
            };
            // On 32-bit targets a variable slot alone can fill the address space.
            let Some(cell) = slot.checked_add(tag) else {
                return Err(Error::Capacity);
            };
            let Some(next) = width.checked_add(cell) else {
                return Err(Error::Capacity);
            };
            width = next;
            i += 1;
        }
        Ok(width)
    }
}
