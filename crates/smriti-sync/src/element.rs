//! Elements: the (object id, state) pairs two engines compare, their 40 bytes on the line, the
//! keyed digests that place an element in the coded stream, and parts of the id space.

use smriti_core::{CompareEntry, CompareState, ObjectId};

/// Bytes of one element: the 32-byte object id, then the 8-byte state.
pub const ELEMENT_BYTES: usize = 40;

/// An element's bytes.
pub type ElementBytes = [u8; ELEMENT_BYTES];

/// The context of the key derivation, fixed for this version of the line.
const KEY_CONTEXT: &str = "smriti-sync 2026-12 element key";

/// The element's bytes: the id, then the state.
#[must_use]
pub fn to_bytes(entry: &CompareEntry) -> ElementBytes {
    let mut out = [0_u8; ELEMENT_BYTES];
    let state = entry.state.to_bytes();
    let source = entry.object.0.iter().chain(state.iter());
    for (slot, byte) in out.iter_mut().zip(source) {
        *slot = *byte;
    }
    out
}

/// The element of 40 bytes; none when its state byte names no presence.
#[must_use]
pub fn from_bytes(bytes: &ElementBytes) -> Option<CompareEntry> {
    let mut object = [0_u8; 32];
    let mut state = [0_u8; 8];
    for (slot, byte) in object.iter_mut().chain(state.iter_mut()).zip(bytes.iter()) {
        *slot = *byte;
    }
    Some(CompareEntry {
        object: ObjectId(object),
        state: CompareState::from_bytes(state)?,
    })
}

/// The two digests of an element under a session's key: its check, which tells a pure cell,
/// and the seed of its walk through the cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Digests {
    /// Tells a cell holding this element alone from any mixture.
    pub check: u64,
    /// Seeds the element's walk through the coded cells.
    pub seed: u64,
}

/// The key of one comparison. Every digest of an element is keyed by it, so two sessions place
/// elements differently and a set crafted against one session does nothing to another.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SessionKey([u8; 32]);

impl SessionKey {
    /// The key of session `session`.
    #[must_use]
    pub fn new(session: u64) -> SessionKey {
        SessionKey(blake3::derive_key(KEY_CONTEXT, &session.to_le_bytes()))
    }

    /// The digests of an element's bytes.
    #[must_use]
    pub fn digests(&self, bytes: &ElementBytes) -> Digests {
        let hash = blake3::keyed_hash(&self.0, bytes);
        let mut words = hash
            .as_bytes()
            .as_chunks::<8>()
            .0
            .iter()
            .map(|chunk| u64::from_le_bytes(*chunk));
        let check = words.next().unwrap_or(0);
        let seed = words.next().unwrap_or(0);
        Digests { check, seed }
    }
}

impl core::fmt::Debug for SessionKey {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("SessionKey(..)")
    }
}

/// The most bits a part may fix: 2^20 parts at most.
pub const PART_BITS_MAX: u8 = 20;

/// A part of the id space: the ids whose first `bits` bits equal `value`. A comparison whose
/// difference is larger than its budget splits its part in two and compares each half alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Part {
    /// How many leading bits are fixed, at most `PART_BITS_MAX`.
    pub bits: u8,
    /// Their value.
    pub value: u32,
}

impl Part {
    /// The whole id space.
    pub const WHOLE: Part = Part { bits: 0, value: 0 };

    /// True when the part fits its limits: at most `PART_BITS_MAX` bits, a value within them.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.bits <= PART_BITS_MAX
            && 1_u32
                .checked_shl(u32::from(self.bits))
                .is_some_and(|parts| self.value < parts)
    }

    /// True when `object` lies in this part.
    #[must_use]
    pub fn contains(self, object: &ObjectId) -> bool {
        if self.bits == 0 {
            return true;
        }
        let mut head = [0_u8; 4];
        for (slot, byte) in head.iter_mut().zip(object.0.iter()) {
            *slot = *byte;
        }
        let drop = 32_u32.saturating_sub(u32::from(self.bits));
        u32::from_be_bytes(head).checked_shr(drop) == Some(self.value)
    }

    /// The two halves of this part, lower first; none at the limit.
    #[must_use]
    pub fn halves(self) -> Option<(Part, Part)> {
        if self.bits >= PART_BITS_MAX {
            return None;
        }
        let bits = self.bits.checked_add(1)?;
        let low = self.value.checked_mul(2)?;
        let high = low.checked_add(1)?;
        Some((Part { bits, value: low }, Part { bits, value: high }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smriti_core::Presence;

    fn entry(first: u8) -> CompareEntry {
        let mut object = [9_u8; 32];
        object[0] = first;
        CompareEntry {
            object: ObjectId(object),
            state: CompareState {
                manifest: [1, 2, 3, 4, 5, 6, 7],
                presence: Presence::Held,
            },
        }
    }

    // covers: REQ-SYNC-002
    #[test]
    fn an_element_reads_back_as_written_and_a_bad_presence_is_refused() {
        let element = entry(0x42);
        let bytes = to_bytes(&element);
        assert_eq!(from_bytes(&bytes), Some(element));
        let mut bad = bytes;
        bad[39] = 0;
        assert_eq!(from_bytes(&bad), None);
    }

    // covers: REQ-SYNC-005
    #[test]
    fn parts_split_the_id_space_without_overlap() {
        let (low, high) = Part::WHOLE.halves().unwrap();
        for first in [0_u8, 0x7f, 0x80, 0xff] {
            let object = entry(first).object;
            assert!(Part::WHOLE.contains(&object));
            assert_ne!(low.contains(&object), high.contains(&object));
        }
        let deepest = Part {
            bits: PART_BITS_MAX,
            value: 3,
        };
        assert!(deepest.is_valid());
        assert_eq!(deepest.halves(), None);
        assert!(!Part { bits: 2, value: 4 }.is_valid());
    }
}
