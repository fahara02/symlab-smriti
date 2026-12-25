//! Coded cells: the exclusive-or of the elements that lie in a cell, the exclusive-or of their
//! checks, and how many there are. The difference of two engines' cells holds only the
//! elements one of them has; a cell that holds one element alone is pure and gives it up.

use smriti_core::CompareEntry;

use crate::element::{ELEMENT_BYTES, ElementBytes, SessionKey, from_bytes};

/// Which engine holds an element the other lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// Only the engine that asks (this one).
    Here,
    /// Only the engine that tells (the other one).
    There,
}

/// One coded cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    /// The exclusive-or of the elements' bytes.
    pub sum: ElementBytes,
    /// The exclusive-or of the elements' checks.
    pub check: u64,
    /// How many elements: the teller's count, or after subtraction there less here.
    pub count: i64,
}

impl Cell {
    /// The cell that holds nothing.
    pub const EMPTY: Cell = Cell {
        sum: [0; ELEMENT_BYTES],
        check: 0,
        count: 0,
    };

    /// Adds (`up`) or takes out an element.
    pub fn toggle(&mut self, bytes: &ElementBytes, check: u64, up: bool) {
        for (slot, byte) in self.sum.iter_mut().zip(bytes.iter()) {
            *slot ^= *byte;
        }
        self.check ^= check;
        self.count = if up {
            self.count.saturating_add(1)
        } else {
            self.count.saturating_sub(1)
        };
    }

    /// This cell less `other`: what one side holds that the other does not.
    #[must_use]
    pub fn minus(&self, other: &Cell) -> Cell {
        let mut out = *self;
        for (slot, byte) in out.sum.iter_mut().zip(other.sum.iter()) {
            *slot ^= *byte;
        }
        out.check ^= other.check;
        out.count = self.count.saturating_sub(other.count);
        out
    }

    /// True when the cell holds nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.count == 0 && self.check == 0 && self.sum.iter().all(|byte| *byte == 0)
    }

    /// The element a pure cell holds alone, and the side that holds it; none for a cell that
    /// is empty or holds a mixture. Pure means: a count of one either way, and a check equal to
    /// the element's own keyed check (a false match has a chance of 2^-64).
    #[must_use]
    pub fn pure(&self, key: &SessionKey) -> Option<(CompareEntry, Side)> {
        let side = match self.count {
            1 => Side::There,
            -1 => Side::Here,
            _ => return None,
        };
        if key.digests(&self.sum).check != self.check {
            return None;
        }
        Some((from_bytes(&self.sum)?, side))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::element::to_bytes;
    use smriti_core::{CompareState, ObjectId, Presence};

    fn element(n: u8) -> CompareEntry {
        CompareEntry {
            object: ObjectId([n; 32]),
            state: CompareState {
                manifest: [n; 7],
                presence: Presence::Held,
            },
        }
    }

    // covers: REQ-SYNC-001
    #[test]
    fn a_cell_with_one_element_is_pure_and_a_mixture_is_not() {
        let key = SessionKey::new(7);
        let (one, two) = (element(1), element(2));
        let (b1, b2) = (to_bytes(&one), to_bytes(&two));
        let mut cell = Cell::EMPTY;
        cell.toggle(&b1, key.digests(&b1).check, true);
        assert_eq!(cell.pure(&key), Some((one, Side::There)));
        cell.toggle(&b2, key.digests(&b2).check, true);
        assert_eq!(cell.pure(&key), None);
        let mut here = Cell::EMPTY;
        here.toggle(&b2, key.digests(&b2).check, true);
        here.toggle(&b1, key.digests(&b1).check, true);
        here.toggle(&b1, key.digests(&b1).check, true);
        let difference = cell.minus(&here);
        assert_eq!(difference.pure(&key), Some((one, Side::Here)));
        assert!(cell.minus(&cell).is_empty());
        let mut single = Cell::EMPTY;
        single.toggle(&b1, key.digests(&b1).check, true);
        assert_eq!(single.pure(&SessionKey::new(8)), None);
    }
}
