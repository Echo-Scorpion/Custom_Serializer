//! Bounded positional Serde packets with a reusable, private staging vector.
use super::MAX_BYTES;
use custom_serializer::{Error, Result};
use serde::{
    de::{DeserializeSeed, Error as _, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use std::fmt;

#[derive(Clone, Copy)]
pub(super) enum Control {
    Json,
    Postcard,
}

impl Control {
    pub fn write<'a>(&self, packet: &impl Serialize, out: &'a mut Vec<u8>) -> &'a [u8] {
        match self {
            Self::Json => {
                out.clear();
                serde_json::to_writer(&mut *out, packet).unwrap();
                out
            }
            Self::Postcard => postcard::to_slice(packet, out).unwrap(),
        }
    }

    pub fn read<'de, H, T>(
        self,
        bytes: &'de [u8],
        expected: H,
        out: &mut Vec<T>,
        limit: usize,
    ) -> Result<()>
    where
        H: Deserialize<'de> + PartialEq,
        T: Deserialize<'de>,
    {
        if bytes.len() > MAX_BYTES {
            return Err(Error::Limit("control bytes"));
        }
        let packet = Packet {
            expected,
            items: Items { out, limit },
        };
        match self {
            Self::Json => {
                let mut de = serde_json::Deserializer::from_slice(bytes);
                de.deserialize_tuple(2, packet)
                    .and_then(|()| de.end())
                    .map_err(|_| Error::Invalid("JSON packet"))
            }
            Self::Postcard => {
                let mut de = postcard::Deserializer::from_bytes(bytes);
                let invalid = Error::Invalid("Postcard packet");
                de.deserialize_tuple(2, packet)
                    .map_err(|_| invalid.clone())?;
                if !de.finalize().map_err(|_| invalid.clone())?.is_empty() {
                    return Err(invalid);
                }
                Ok(())
            }
        }
    }
}

struct Packet<'a, H, T> {
    expected: H,
    items: Items<'a, T>,
}

impl<'de, H, T> Visitor<'de> for Packet<'_, H, T>
where
    H: Deserialize<'de> + PartialEq,
    T: Deserialize<'de>,
{
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a checkpoint and rows")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        if seq.next_element::<H>()? != Some(self.expected) {
            return Err(A::Error::custom("wrong checkpoint"));
        }
        seq.next_element_seed(self.items)?
            .ok_or_else(|| A::Error::custom("missing rows"))
    }
}

struct Items<'a, T> {
    out: &'a mut Vec<T>,
    limit: usize,
}

impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for Items<'_, T> {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, de: D) -> std::result::Result<(), D::Error> {
        de.deserialize_seq(self)
    }
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for Items<'_, T> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a bounded sequence")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<(), A::Error> {
        self.out.clear();
        // Never use an untrusted length as an allocation request.
        if seq.size_hint().is_some_and(|n| n > self.limit) {
            return Err(A::Error::custom("oversized sequence"));
        }
        while let Some(item) = seq.next_element()? {
            if self.out.len() == self.limit {
                return Err(A::Error::custom("too many rows"));
            }
            self.out.push(item);
        }
        Ok(())
    }
}
