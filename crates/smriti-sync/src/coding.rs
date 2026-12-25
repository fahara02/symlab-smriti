//! The coded stream of one engine's set: cell `i` holds every element whose walk passes `i`.
//! A range of cells is made in one pass over the set, holding only the range in memory; the
//! set itself is read from the engine's index as often as asked, never held.

use smriti_core::CompareEntry;

use crate::cell::Cell;
use crate::element::{Part, SessionKey, to_bytes};
use crate::mapping::Walk;

/// A snapshot of one engine's (object id, state) pairs. Every pass over it gives the same
/// pairs, each once, in any order, until the snapshot is let go.
pub trait ElementSource {
    /// A digest of the snapshot: equal digests mean equal sets. A change of the set during a
    /// comparison shows here, and the comparison starts again.
    fn snapshot(&self) -> [u8; 32];

    /// Gives every pair whose object lies in `part` to `visitor`. Pairs outside the part may be
    /// given too; they are left out.
    fn visit(&self, part: Part, visitor: &mut dyn FnMut(&CompareEntry));
}

/// A range of cells: the first cell's index and how many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    /// The first cell.
    pub start: u64,
    /// How many cells.
    pub count: u32,
}

impl Range {
    /// The cell after the last.
    #[must_use]
    pub fn end(self) -> u64 {
        self.start.saturating_add(u64::from(self.count))
    }

    /// True when `cell` lies in the range.
    #[must_use]
    pub fn holds(self, cell: u64) -> bool {
        cell >= self.start && cell < self.end()
    }

    /// The position of `cell` in the range, if it lies there.
    #[must_use]
    pub fn position(self, cell: u64) -> Option<usize> {
        if !self.holds(cell) {
            return None;
        }
        usize::try_from(cell.saturating_sub(self.start)).ok()
    }
}

/// The cells of `range` for the pairs of `source` in `part`, under `key`: one pass.
#[must_use]
pub fn code_range(
    source: &dyn ElementSource,
    key: &SessionKey,
    part: Part,
    range: Range,
) -> Vec<Cell> {
    let mut cells = vec![Cell::EMPTY; usize::try_from(range.count).unwrap_or(0)];
    source.visit(part, &mut |entry| {
        if part.contains(&entry.object) {
            add_entry(&mut cells, key, range, entry);
        }
    });
    cells
}

/// Adds one pair to every cell of the range its walk passes.
fn add_entry(cells: &mut [Cell], key: &SessionKey, range: Range, entry: &CompareEntry) {
    let bytes = to_bytes(entry);
    let digests = key.digests(&bytes);
    let mut walk = Walk::new(digests.seed);
    walk.reach(range.start);
    let end = range.end();
    while walk.index() < end {
        if let Some(cell) = range
            .position(walk.index())
            .and_then(|position| cells.get_mut(position))
        {
            cell.toggle(&bytes, digests.check, true);
        }
        walk.advance();
    }
}
