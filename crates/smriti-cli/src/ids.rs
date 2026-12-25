//! Ids as people write them: an object as 64 hexadecimal digits, a place as a UUID, a domain
//! node as its name. A node's number is taken from the SHA-256 of its level and name, so the
//! same name gives the same node in every run, and the journal never sees the name itself.

use std::time::{SystemTime, UNIX_EPOCH};

use smriti_core::{DomainId, ObjectId, PlaceId};
use smriti_store::{sha256_bytes, to_hex};

/// The places in a UUID's text after which a `-` is written, counted in bytes.
const UUID_DASHES_AFTER: [usize; 4] = [4, 6, 8, 10];

/// An object id as 64 lowercase hexadecimal digits.
pub fn object_text(id: ObjectId) -> String {
    to_hex(&id.0)
}

/// Reads an object id from 64 hexadecimal digits.
pub fn parse_object(text: &str) -> Option<ObjectId> {
    let digits = text.trim().as_bytes();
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

/// A place id as a UUID: `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
pub fn place_text(id: PlaceId) -> String {
    let mut text = String::with_capacity(36);
    for (position, byte) in id.0.iter().enumerate() {
        if UUID_DASHES_AFTER.contains(&position) {
            text.push('-');
        }
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

/// Reads a place id from a UUID, with or without its dashes.
pub fn parse_place(text: &str) -> Option<PlaceId> {
    let digits: String = text.trim().chars().filter(|digit| *digit != '-').collect();
    smriti_store::PlaceId::from_hex(&digits).map(|id| PlaceId(id.0))
}

/// The node of the domain tree named `name` at `level` (`site`, `device` or `volume`).
pub fn domain_id(level: &str, name: &str) -> DomainId {
    let [first, second, third, fourth, ..] = sha256_bytes(format!("{level}:{name}").as_bytes());
    DomainId(u32::from_be_bytes([first, second, third, fourth]))
}

/// A new random UUID (version 4), from the clock, the process and the caller's `salt`.
pub fn new_uuid(salt: &str) -> PlaceId {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let seed = format!("{nanos}:{}:{salt}", std::process::id());
    let digest = sha256_bytes(seed.as_bytes());
    let mut bytes = [0_u8; 16];
    for (slot, byte) in bytes.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    if let Some(version) = bytes.get_mut(6) {
        *version = (*version & 0x0F) | 0x40;
    }
    if let Some(variant) = bytes.get_mut(8) {
        *variant = (*variant & 0x3F) | 0x80;
    }
    PlaceId(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-CLI-001
    #[test]
    fn ids_read_back_as_they_are_written() {
        let place = new_uuid("a");
        assert_eq!(parse_place(&place_text(place)), Some(place));
        assert_eq!(place_text(place).len(), 36);
        let object = ObjectId([0xAB; 32]);
        assert_eq!(parse_object(&object_text(object)), Some(object));
        assert_eq!(parse_object("abc"), None);
        assert_ne!(domain_id("site", "north"), domain_id("device", "north"));
        assert_eq!(domain_id("site", "north"), domain_id("site", "north"));
    }
}
