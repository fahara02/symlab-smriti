//! The byte forms of the line's fields: LEB128 whole numbers, zigzagged signed numbers, fixed
//! bytes and byte strings with their length first. Reading never indexes and never panics:
//! cut or overlong input is a typed error.

use crate::wire::WireError;

/// Payload bits of one LEB128 byte.
const LEB_BITS: u32 = 7;
/// The "more bytes follow" marker of LEB128.
const LEB_MORE: u8 = 0x80;
/// The most bytes of one LEB128 number.
const LEB_BYTES_MAX: u32 = 10;

/// Collects a frame's bytes.
#[derive(Clone, Debug, Default)]
pub struct Writer {
    /// The bytes so far.
    bytes: Vec<u8>,
}

impl Writer {
    /// The bytes written.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Writes one byte.
    pub fn byte(&mut self, value: u8) {
        self.bytes.push(value);
    }

    /// Writes bytes of a size both sides know.
    pub fn fixed(&mut self, value: &[u8]) {
        self.bytes.extend_from_slice(value);
    }

    /// Writes a whole number as LEB128.
    pub fn varint(&mut self, value: u64) {
        let mut rest = value;
        for _ in 0..LEB_BYTES_MAX {
            let low = u8::try_from(rest & 0x7f).unwrap_or(0);
            rest = rest.checked_shr(LEB_BITS).unwrap_or(0);
            if rest == 0 {
                self.bytes.push(low);
                return;
            }
            self.bytes.push(low | LEB_MORE);
        }
    }

    /// Writes a signed number, zigzagged.
    pub fn zigzag(&mut self, value: i64) {
        let folded = value.wrapping_shl(1) ^ value.wrapping_shr(63);
        self.varint(u64::from_le_bytes(folded.to_le_bytes()));
    }

    /// Writes a byte string: its length, then its bytes.
    pub fn blob(&mut self, value: &[u8]) {
        self.varint(u64::try_from(value.len()).unwrap_or(u64::MAX));
        self.bytes.extend_from_slice(value);
    }
}

/// Reads a frame's bytes from the front.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    /// What is left to read.
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader of `bytes`.
    #[must_use]
    pub fn new(bytes: &'a [u8]) -> Reader<'a> {
        Reader { rest: bytes }
    }

    /// Reads one byte.
    ///
    /// # Errors
    ///
    /// `Short` at the end.
    pub fn byte(&mut self) -> Result<u8, WireError> {
        let (first, rest) = self.rest.split_first().ok_or(WireError::Short)?;
        self.rest = rest;
        Ok(*first)
    }

    /// Reads `N` bytes.
    ///
    /// # Errors
    ///
    /// `Short` when fewer are left.
    pub fn fixed<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        let (head, rest) = self.rest.split_at_checked(N).ok_or(WireError::Short)?;
        self.rest = rest;
        head.try_into().map_err(|_size| WireError::Short)
    }

    /// Reads a LEB128 whole number.
    ///
    /// # Errors
    ///
    /// `Short` when cut, `Limit` when longer than ten bytes or past 64 bits.
    pub fn varint(&mut self) -> Result<u64, WireError> {
        let mut value: u64 = 0;
        for step in 0..LEB_BYTES_MAX {
            let byte = self.byte()?;
            let shift = step.saturating_mul(LEB_BITS);
            let part = u64::from(byte & 0x7f);
            let placed = part.checked_shl(shift).ok_or(WireError::Limit("number"))?;
            if placed.checked_shr(shift) != Some(part) {
                return Err(WireError::Limit("number"));
            }
            value |= placed;
            if byte & LEB_MORE == 0 {
                return Ok(value);
            }
        }
        Err(WireError::Limit("number"))
    }

    /// Reads a whole number that must fit `T`.
    ///
    /// # Errors
    ///
    /// As `varint`, and `Limit(field)` when it does not fit.
    pub fn narrow<T: TryFrom<u64>>(&mut self, field: &'static str) -> Result<T, WireError> {
        T::try_from(self.varint()?).map_err(|_wide| WireError::Limit(field))
    }

    /// Reads a zigzagged signed number.
    ///
    /// # Errors
    ///
    /// As `varint`.
    pub fn zigzag(&mut self) -> Result<i64, WireError> {
        let raw = self.varint()?;
        let half = i64::from_le_bytes(raw.checked_shr(1).unwrap_or(0).to_le_bytes());
        let sign = i64::from_le_bytes((raw & 1).to_le_bytes()).wrapping_neg();
        Ok(half ^ sign)
    }

    /// Reads a byte string of at most `max` bytes.
    ///
    /// # Errors
    ///
    /// `Limit` when longer than `max`, `Short` when cut.
    pub fn blob(&mut self, max: u32) -> Result<Vec<u8>, WireError> {
        let length = self.narrow::<u32>("length")?;
        if length > max {
            return Err(WireError::Limit("length"));
        }
        let length = usize::try_from(length).map_err(|_wide| WireError::Limit("length"))?;
        let (head, rest) = self.rest.split_at_checked(length).ok_or(WireError::Short)?;
        self.rest = rest;
        Ok(head.to_vec())
    }

    /// Ends the reading.
    ///
    /// # Errors
    ///
    /// `Trailing` when bytes are left.
    pub fn finish(&self) -> Result<(), WireError> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(WireError::Trailing)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-SYNC-013
    #[test]
    fn numbers_read_back_as_written_and_overlong_ones_are_refused() {
        for value in [0_u64, 1, 127, 128, 300, u64::from(u32::MAX), u64::MAX] {
            let mut out = Writer::default();
            out.varint(value);
            let bytes = out.into_bytes();
            assert_eq!(Reader::new(&bytes).varint(), Ok(value));
        }
        for value in [0_i64, 1, -1, 63, -64, i64::MAX, i64::MIN] {
            let mut out = Writer::default();
            out.zigzag(value);
            let bytes = out.into_bytes();
            assert_eq!(Reader::new(&bytes).zigzag(), Ok(value));
        }
        let overlong = [0xff_u8; 11];
        assert!(Reader::new(&overlong).varint().is_err());
        let past = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f];
        assert_eq!(Reader::new(&past).varint(), Err(WireError::Limit("number")));
        assert_eq!(Reader::new(&[0x80]).varint(), Err(WireError::Short));
    }
}
