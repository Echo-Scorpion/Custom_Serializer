//! Optional support for applications that also use Serde-based formats.
use crate::{BoundedText, Presence};
use serde_core::{de, ser, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;

impl<T: Serialize> Serialize for Presence<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Missing => Err(ser::Error::custom(
                "skip missing fields with Presence::is_missing",
            )),
            Self::Null => serializer.serialize_none(),
            Self::Value(value) => serializer.serialize_some(value),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Presence<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Option::<T>::deserialize(deserializer)? {
            Some(value) => Self::Value(value),
            None => Self::Null,
        })
    }
}

impl<const N: usize> Serialize for BoundedText<N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de, const N: usize> Deserialize<'de> for BoundedText<N> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Text<const SIZE: usize>;
        impl<'de, const SIZE: usize> de::Visitor<'de> for Text<SIZE> {
            type Value = BoundedText<SIZE>;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                write!(formatter, "UTF-8 text of at most {SIZE} bytes")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<Self::Value, E> {
                BoundedText::<SIZE>::new(value).map_err(E::custom)
            }
        }
        deserializer.deserialize_str(Text::<N>)
    }
}
