//! The peeler: takes the difference cells in order, finds pure cells, and takes each element
//! found out of every cell its walk passes, those received and those still to come. It holds
//! at most `budget` cells and `budget` elements: memory proportional to the difference, never
//! to the archive, and bounded.

use smriti_core::CompareEntry;

use crate::cell::{Cell, Side};
use crate::element::{ElementBytes, SessionKey, to_bytes};
use crate::mapping::Walk;

/// An element one side holds and the other lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Found {
    /// The pair.
    pub entry: CompareEntry,
    /// The side that holds it.
    pub side: Side,
}

/// An element found, with its walk at the first cell not yet received.
#[derive(Clone, Copy, Debug)]
struct Known {
    /// Its bytes.
    bytes: ElementBytes,
    /// Its check.
    check: u64,
    /// The side that holds it.
    side: Side,
    /// Its walk.
    walk: Walk,
}

/// The decoder of one part's difference.
#[derive(Clone, Debug)]
pub struct Peeler {
    /// The session's key.
    key: SessionKey,
    /// The most cells, and the most elements, held.
    budget: usize,
    /// The difference cells received, with the elements found taken out.
    cells: Vec<Cell>,
    /// The elements found.
    known: Vec<Known>,
    /// Cells to look at for purity.
    queue: Vec<usize>,
    /// How many cells are not empty.
    nonempty: usize,
}

impl Peeler {
    /// A peeler that holds at most `budget` cells and elements.
    #[must_use]
    pub fn new(key: SessionKey, budget: usize) -> Peeler {
        Peeler {
            key,
            budget,
            cells: Vec::new(),
            known: Vec::new(),
            queue: Vec::new(),
            nonempty: 0,
        }
    }

    /// How many cells were taken.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// True before the first cell.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// True when the budget is used up and the difference is not decoded.
    #[must_use]
    pub fn is_full(&self) -> bool {
        !self.is_done() && (self.cells.len() >= self.budget || self.known.len() >= self.budget)
    }

    /// True when every cell taken is empty: the whole difference is found. Every element lies
    /// in cell 0, so an element not found would leave cell 0 full.
    #[must_use]
    pub fn is_done(&self) -> bool {
        !self.cells.is_empty() && self.nonempty == 0
    }

    /// The elements found so far.
    pub fn found(&self) -> impl Iterator<Item = Found> + '_ {
        self.known.iter().filter_map(|known| {
            let entry = crate::element::from_bytes(&known.bytes)?;
            Some(Found {
                entry,
                side: known.side,
            })
        })
    }

    /// Takes the next difference cell (the teller's less this side's) and peels what it can.
    /// A cell past the budget is refused and false.
    pub fn push(&mut self, cell: Cell) -> bool {
        if self.cells.len() >= self.budget {
            return false;
        }
        let index = u64::try_from(self.cells.len()).unwrap_or(u64::MAX);
        let mut cell = cell;
        for known in &mut self.known {
            if known.walk.index() == index {
                cell.toggle(&known.bytes, known.check, known.side == Side::Here);
                known.walk.advance();
            }
        }
        if !cell.is_empty() {
            self.nonempty = self.nonempty.saturating_add(1);
        }
        self.queue.push(self.cells.len());
        self.cells.push(cell);
        self.drain();
        true
    }

    /// Peels pure cells until none is left to look at, or the budget of elements is used.
    fn drain(&mut self) {
        while let Some(position) = self.queue.pop() {
            if self.known.len() >= self.budget {
                self.queue.clear();
                return;
            }
            self.peel(position);
        }
    }

    /// If the cell at `position` is pure, takes its element out of every cell received.
    fn peel(&mut self, position: usize) {
        let Some((entry, side)) = self
            .cells
            .get(position)
            .and_then(|cell| cell.pure(&self.key))
        else {
            return;
        };
        let bytes = to_bytes(&entry);
        let digests = self.key.digests(&bytes);
        let mut walk = Walk::new(digests.seed);
        let received = u64::try_from(self.cells.len()).unwrap_or(u64::MAX);
        while walk.index() < received {
            self.take_out(walk.index(), (&bytes, digests.check, side));
            walk.advance();
        }
        self.known.push(Known {
            bytes,
            check: digests.check,
            side,
            walk,
        });
    }

    /// Takes an element held by `side` out of cell `index`, and looks at the cell again.
    fn take_out(&mut self, index: u64, (bytes, check, side): (&ElementBytes, u64, Side)) {
        let Some(position) = usize::try_from(index).ok() else {
            return;
        };
        let Some(cell) = self.cells.get_mut(position) else {
            return;
        };
        let was_empty = cell.is_empty();
        cell.toggle(bytes, check, side == Side::Here);
        match (was_empty, cell.is_empty()) {
            (false, true) => self.nonempty = self.nonempty.saturating_sub(1),
            (true, false) => self.nonempty = self.nonempty.saturating_add(1),
            (true, true) | (false, false) => {}
        }
        self.queue.push(position);
    }
}
