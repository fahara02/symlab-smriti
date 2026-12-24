//! Ids. An object is named by the SHA-256 of its whole file, given by the edge; a place by the
//! UUID written on it; a domain node by the number a person gave it. They are types of their
//! own, so one cannot be passed for another.

use std::fmt;

/// The identity of an object: the SHA-256 of the whole file, as 32 bytes. The core never
/// hashes file content; the edge does, and says the result.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub [u8; 32]);

/// The hash of one journal record, by the injected chain hash.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordHash(pub [u8; 32]);

/// A place, known by the UUID written on it, never by its path.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaceId(pub [u8; 16]);

/// A node of the declared domain tree (a site, a device or a volume), numbered by a person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DomainId(pub u32);

/// Bytes of an id shown in `Debug`: enough to tell ids apart in a report.
const SHOWN_BYTES: usize = 4;

/// Writes the first bytes of `bytes` in hexadecimal.
fn short_hex(bytes: &[u8], formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
    for byte in bytes.iter().take(SHOWN_BYTES) {
        write!(formatter, "{byte:02x}")?;
    }
    Ok(())
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("object:")?;
        short_hex(&self.0, formatter)
    }
}

impl fmt::Debug for RecordHash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("hash:")?;
        short_hex(&self.0, formatter)
    }
}

impl fmt::Debug for PlaceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("place:")?;
        short_hex(&self.0, formatter)
    }
}
