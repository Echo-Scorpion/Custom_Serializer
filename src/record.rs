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

/// Conversion between one Rust value and its wire representation.
pub trait Wire<'de>: Sized {
    const KIND: Kind;
    const MODE: Mode = Mode::Required;
    const MAX_LEN: u32 = 0;
    const TAG: u32 = 0;
    fn as_value(&self) -> Result<Value<'_>>;
    fn from_value(value: Value<'de>) -> Result<Self>;
}

impl<'de> Wire<'de> for String {
    const KIND: Kind = Kind::Text;
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Text(self))
    }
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
            #[inline(always)]
            fn as_value(&self) -> Result<Value<'_>> {
                Ok(Value::$k(*self))
            }
            #[inline(always)]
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
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Text(self))
    }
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
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Bytes(self))
    }
    fn from_value(value: Value<'de>) -> Result<Self> {
        if let Value::Bytes(v) = value {
            Ok(v)
        } else {
            Err(Error::SchemaMismatch)
        }
    }
}
impl<'de> Wire<'de> for Vec<u8> {
    const KIND: Kind = Kind::Bytes;
    fn as_value(&self) -> Result<Value<'_>> {
        Ok(Value::Bytes(self))
    }
    fn from_value(value: Value<'de>) -> Result<Self> {
        <&[u8] as Wire>::from_value(value).map(<[u8]>::to_vec)
    }
}
impl<'de, T: Wire<'de>> Wire<'de> for Option<T> {
    const KIND: Kind = T::KIND;
    const MAX_LEN: u32 = T::MAX_LEN;
    const TAG: u32 = T::TAG;
    const MODE: Mode = {
        assert!(matches!(T::MODE, Mode::Required), "nested optional field");
        Mode::Nullable
    };
    fn as_value(&self) -> Result<Value<'_>> {
        match self {
            Some(t) => t.as_value(),
            None => Ok(Value::Null),
        }
    }
    fn from_value(v: Value<'de>) -> Result<Self> {
        if v == Value::Null {
            Ok(None)
        } else {
            T::from_value(v).map(Some)
        }
    }
}
impl<'de, T: Wire<'de>> Wire<'de> for Presence<T> {
    const KIND: Kind = T::KIND;
    const MAX_LEN: u32 = T::MAX_LEN;
    const TAG: u32 = T::TAG;
    const MODE: Mode = {
        assert!(matches!(T::MODE, Mode::Required), "nested optional field");
        Mode::Optional
    };
    fn as_value(&self) -> Result<Value<'_>> {
        match self {
            Self::Missing => Ok(Value::Missing),
            Self::Null => Ok(Value::Null),
            Self::Value(t) => t.as_value(),
        }
    }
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
    fn field(&self, index: usize) -> Result<Value<'_>>;
    fn read(next: impl FnMut() -> Result<Value<'de>>) -> Result<Self>;
}
impl Kind {
    /// Byte width of a scalar in the uncompressed layouts.
    pub fn width(self) -> Option<usize> {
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
    pub(crate) fn check_value(self, n: usize, limits: crate::Limits) -> Result<()> {
        limits.value(n)?;
        if self.max_len > 0 && n > self.max_len as usize {
            return Err(Error::Limit("declared field width"));
        }
        Ok(())
    }

    pub(crate) fn slot(self) -> Result<usize> {
        if let Some(w) = self.kind.width() {
            return Ok(w);
        }
        if self.max_len == 0 {
            return Err(Error::Invalid("unbounded fixed field"));
        }
        4usize
            .checked_add(self.max_len as usize)
            .ok_or(Error::Capacity)
    }
}

impl Schema {
    pub(crate) fn validate(self) -> Result<()> {
        if self.id == 0
            || self.version == 0
            || self.fields.is_empty()
            || self.fields.len() > u16::MAX as usize
        {
            return Err(Error::Invalid("schema"));
        }
        let mut last = 0;
        for field in self.fields {
            if field.id <= last || (field.max_len > 0 && field.kind.width().is_some()) {
                return Err(Error::Invalid("field descriptor"));
            }
            last = field.id;
        }
        Ok(())
    }
    /// Width of one row with padding and optional tags. Fails for unbounded text or bytes.
    pub fn fixed_width(self) -> Result<usize> {
        self.validate()?;
        self.fields.iter().try_fold(0usize, |acc, f| {
            acc.checked_add(f.slot()?)
                .and_then(|n| n.checked_add(usize::from(f.mode != Mode::Required)))
                .ok_or(Error::Capacity)
        })
    }
}
