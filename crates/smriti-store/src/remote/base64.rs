//! Standard base64 (RFC 4648, with padding), for `Content-MD5` and digest headers.

/// The alphabet.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Encodes `bytes`.
pub fn encode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().saturating_mul(4).saturating_div(3));
    for group in bytes.chunks(3) {
        let first = group.first().copied().unwrap_or(0);
        let second = group.get(1).copied();
        let third = group.get(2).copied();
        let number = u32::from(first) << 16
            | u32::from(second.unwrap_or(0)) << 8
            | u32::from(third.unwrap_or(0));
        text.push(symbol(number >> 18));
        text.push(symbol(number >> 12));
        text.push(if second.is_some() {
            symbol(number >> 6)
        } else {
            '='
        });
        text.push(if third.is_some() { symbol(number) } else { '=' });
    }
    text
}

fn symbol(bits: u32) -> char {
    let index = usize::try_from(bits & 0x3f).unwrap_or(0);
    ALPHABET.get(index).map_or('=', |byte| char::from(*byte))
}

/// Decodes padded base64; `None` for anything else.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.trim().as_bytes();
    if bytes.len().checked_rem(4)? != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len());
    for group in bytes.chunks(4) {
        let padding = group.iter().rev().take_while(|byte| **byte == b'=').count();
        if padding > 2 {
            return None;
        }
        let mut number: u32 = 0;
        for byte in group {
            let value = if *byte == b'=' { 0 } else { value_of(*byte)? };
            number = number << 6 | value;
        }
        let keep = 3_usize.checked_sub(padding)?;
        out.extend(number.to_be_bytes().iter().skip(1).take(keep));
    }
    Some(out)
}

fn value_of(byte: u8) -> Option<u32> {
    let index = ALPHABET.iter().position(|symbol| *symbol == byte)?;
    u32::try_from(index).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn round_trips() {
        for length in 0..40_u8 {
            let bytes: Vec<u8> = (0..length).map(|at| at.wrapping_mul(37)).collect();
            assert_eq!(decode(&encode(&bytes)), Some(bytes));
        }
        assert_eq!(decode("Zg="), None);
        assert_eq!(decode("Z!=="), None);
    }
}
