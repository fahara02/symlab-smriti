//! The identity of an object and a sender's own hash of it. Kept plain (`ObjectId([u8; 32])`,
//! as in the core), so they can be joined to the core's types later.

use std::fmt;

use smriti_store::to_hex as hex_of;

/// The identity of an object: the SHA-256 of the whole file.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub [u8; 32]);

/// A hash a sender computed by its own method (for example over the data part only). Kept and
/// checked by an adapter that knows the method; never used as the identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ForeignDigest {
    /// The method's name, as configured: a word, no spaces.
    pub method: String,
    /// The value, as the sender wrote it.
    pub value: String,
}

impl ObjectId {
    /// The 64 lowercase hexadecimal digits.
    pub fn to_hex(&self) -> String {
        hex_of(&self.0)
    }

    /// Reads 64 hexadecimal digits (either case).
    pub fn from_hex(text: &str) -> Option<ObjectId> {
        let digits = text.as_bytes();
        if digits.len() != 64 {
            return None;
        }
        let mut bytes = [0_u8; 32];
        for (slot, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
            let pair_text = std::str::from_utf8(pair).ok()?;
            *slot = u8::from_str_radix(pair_text, 16).ok()?;
        }
        Some(ObjectId(bytes))
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hex = self.to_hex();
        write!(formatter, "object:{}", hex.get(..8).unwrap_or(&hex))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let id = ObjectId([0xab; 32]);
        assert_eq!(ObjectId::from_hex(&id.to_hex()), Some(id));
        assert_eq!(ObjectId::from_hex("ab"), None);
        assert_eq!(ObjectId::from_hex(&"g".repeat(64)), None);
    }
}
