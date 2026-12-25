//! Ids on the wire: an object id as 64 lowercase hex characters, a place id as a UUID in its
//! canonical lowercase form.

use smriti_core::{ObjectId, PlaceId};

/// Where a UUID's text has a dash, counted in characters.
const DASH_AT: [usize; 4] = [8, 13, 18, 23];
/// After how many hex digits a dash goes.
const DASH_AFTER: [usize; 4] = [8, 12, 16, 20];
/// Characters in a UUID's text.
const UUID_CHARS: usize = 36;

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    smriti_store::to_hex(bytes)
}

/// The wire form of an object id.
pub fn object_text(id: ObjectId) -> String {
    hex(&id.0)
}

/// An object id from its wire form; none for anything else.
pub fn parse_object(text: &str) -> Option<ObjectId> {
    let bytes = parse_hex(text)?;
    Some(ObjectId(<[u8; 32]>::try_from(bytes.as_slice()).ok()?))
}

/// The wire form of a place id.
pub fn place_text(id: PlaceId) -> String {
    let mut text = String::with_capacity(UUID_CHARS);
    for (index, character) in hex(&id.0).chars().enumerate() {
        if DASH_AFTER.contains(&index) {
            text.push('-');
        }
        text.push(character);
    }
    text
}

/// A place id from its wire form; none for anything else.
pub fn parse_place(text: &str) -> Option<PlaceId> {
    if text.chars().count() != UUID_CHARS {
        return None;
    }
    let mut digits = String::with_capacity(32);
    for (index, character) in text.chars().enumerate() {
        let dash_wanted = DASH_AT.contains(&index);
        let is_dash = character == '-';
        if dash_wanted != is_dash {
            return None;
        }
        if !is_dash {
            digits.push(character);
        }
    }
    let bytes = parse_hex(&digits)?;
    Some(PlaceId(<[u8; 16]>::try_from(bytes.as_slice()).ok()?))
}

/// Bytes from lowercase hex; none for an odd count or another character.
pub fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits = text
        .chars()
        .map(lower_hex_digit)
        .collect::<Option<Vec<u8>>>()?;
    let pairs = digits.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return None;
    }
    pairs
        .map(|pair| match pair {
            [high, low] => Some(high.checked_shl(4)? | low),
            _ => None,
        })
        .collect()
}

/// The value of one lowercase hex digit.
fn lower_hex_digit(character: char) -> Option<u8> {
    if character.is_ascii_uppercase() {
        return None;
    }
    u8::try_from(character.to_digit(16)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-API-002
    #[test]
    fn ids_read_back_and_refuse_other_forms() {
        let place = PlaceId([0xab; 16]);
        let text = place_text(place);
        assert_eq!(text, "abababab-abab-abab-abab-abababababab");
        assert_eq!(parse_place(&text), Some(place));
        assert_eq!(parse_place(&text.to_uppercase()), None);
        assert_eq!(parse_place("abababababababababababababababababab"), None);
        let object = ObjectId([0xab; 32]);
        assert_eq!(parse_object(&object_text(object)), Some(object));
        assert_eq!(parse_object("ab"), None);
        assert_eq!(parse_object(&"AB".repeat(32)), None);
    }
}
