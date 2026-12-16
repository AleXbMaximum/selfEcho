//! Identifiers. Each is raw bytes on the wire and in the database, and lowercase hex in text.

use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a valid {kind}: {text:?}")]
pub struct BadId {
    pub kind: &'static str,
    pub text: String,
}

macro_rules! byte_id {
    ($(#[$doc:meta])* $name:ident, $len:literal, $kind:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub [u8; $len]);

        impl $name {
            pub fn as_bytes(&self) -> &[u8; $len] {
                &self.0
            }

            pub fn from_slice(bytes: &[u8]) -> Result<Self, BadId> {
                bytes.try_into().map(Self).map_err(|_| BadId {
                    kind: $kind,
                    text: format!("{} bytes", bytes.len()),
                })
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), &self.to_string()[..8])
            }
        }

        impl FromStr for $name {
            type Err = BadId;

            fn from_str(text: &str) -> Result<Self, BadId> {
                let bad = || BadId { kind: $kind, text: text.to_owned() };
                if text.len() != $len * 2 || !text.is_ascii() {
                    return Err(bad());
                }
                let mut out = [0u8; $len];
                for (i, byte) in out.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| bad())?;
                }
                Ok(Self(out))
            }
        }

        impl Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_bytes(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let bytes = serde_bytes::ByteBuf::deserialize(d)?;
                Self::from_slice(&bytes).map_err(serde::de::Error::custom)
            }
        }
    };
}

byte_id!(
    /// A device: the BLAKE3 hash of its self-signed certificate, which it keeps for life. TLS proves
    /// that a peer holds the matching key, so a verified id needs no further check than membership.
    DeviceId,
    32,
    "device id"
);
byte_id!(
    /// The set of paired devices. Chosen at random by the first device; a joining device adopts it.
    GroupId,
    16,
    "group id"
);
byte_id!(
    /// A file's content: the BLAKE3 hash of its bytes. Two messages with the same content share it.
    FileHash,
    32,
    "file hash"
);

impl GroupId {
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)?;
        Ok(Self(bytes))
    }
}

/// One log entry. `seq` starts at 1 and rises by one for each entry its author writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntryId {
    pub author: DeviceId,
    pub seq: u64,
}

impl fmt::Display for EntryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.author, self.seq)
    }
}

impl FromStr for EntryId {
    type Err = BadId;

    fn from_str(text: &str) -> Result<Self, BadId> {
        let bad = || BadId { kind: "message id", text: text.to_owned() };
        let (author, seq) = text.split_once('-').ok_or_else(bad)?;
        Ok(Self { author: author.parse()?, seq: seq.parse().map_err(|_| bad())? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_survive_text_and_the_wire() {
        let id = EntryId { author: DeviceId([0xab; 32]), seq: 412 };
        assert_eq!(id.to_string().parse::<EntryId>().unwrap(), id);
        let wire = rmp_serde::to_vec_named(&id).unwrap();
        assert_eq!(rmp_serde::from_slice::<EntryId>(&wire).unwrap(), id);
    }

    #[test]
    fn malformed_text_is_refused() {
        for text in ["", "ab", "zz-1", &"é".repeat(32), &format!("{}-x", "ab".repeat(32))] {
            assert!(text.parse::<EntryId>().is_err(), "{text:?}");
            assert!(text.parse::<DeviceId>().is_err(), "{text:?}");
        }
    }
}
