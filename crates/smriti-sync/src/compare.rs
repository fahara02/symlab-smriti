//! The comparison, sans IO. The asker wants ranges of the teller's coded stream, subtracts its
//! own cells for the same range, and peels the difference until every cell is empty. Its
//! wants grow by half of what it took, so the cells on the line stay close to the cells the
//! difference needs. A cut or a lost frame costs a want again for the cells still missing; the
//! asker keeps everything it took. The teller keeps nothing but its last block.
//!
//! The comparison is pinned to both snapshots: when either set changes, it starts again under a
//! new session, so stale frames are ignored and no two sets are mixed. When the difference is
//! larger than the asker's budget of cells, the part of the id space is split in two and each
//! half compared alone: memory stays within the budget whatever the difference.

use crate::cell::Cell;
use crate::coding::{ElementSource, Range, code_range};
use crate::element::{PART_BITS_MAX, Part, SessionKey};
use crate::peel::{Found, Peeler};
use crate::wire::{FRAME_CELLS_MAX, Symbols, Want};

/// The asker's limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct CompareConfig {
    /// The cells of the first want.
    pub first_block: u32,
    /// The most cells of one want.
    pub block_max: u32,
    /// The most cells (and elements found) held for one part: the memory budget.
    pub cells_max: u32,
    /// The most elements found held in all: the difference that can be named at once.
    pub found_max: u32,
    /// A want is sent again for its missing cells after this long without them.
    pub resend_after_ms: u64,
    /// The deepest split of the id space, at most `PART_BITS_MAX`.
    pub part_bits_max: u8,
}

impl Default for CompareConfig {
    fn default() -> CompareConfig {
        CompareConfig {
            first_block: 4,
            block_max: 4096,
            cells_max: 1 << 16,
            found_max: 1 << 22,
            resend_after_ms: 2_000,
            part_bits_max: PART_BITS_MAX,
        }
    }
}

/// How a comparison ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareEnd {
    /// The whole difference is found.
    Decoded,
    /// The difference is larger than `found_max`, or than the deepest split allows.
    TooManyDifferences,
}

/// What the asker counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompareStats {
    /// Cells peeled, over every part and restart.
    pub cells_taken: u64,
    /// Distinct cells received.
    pub cells_received: u64,
    /// Wants sent, first times.
    pub wants: u64,
    /// Wants sent again for missing cells.
    pub resends: u64,
    /// Starts again after a snapshot changed.
    pub restarts: u32,
    /// Splits of a part.
    pub splits: u32,
    /// The most cells held for one part at once.
    pub peak_cells: u64,
}

/// The cells of one want, as they arrive.
#[derive(Clone, Debug)]
struct Block {
    /// The cells wanted.
    range: Range,
    /// This side's cells for the range.
    local: Vec<Cell>,
    /// The difference cells received, by position.
    remote: Vec<Option<Cell>>,
    /// How many were peeled.
    fed: usize,
    /// When the want was last sent.
    asked_at: u64,
}

/// The engine that asks: it learns the whole difference, from both sides.
#[derive(Clone, Debug)]
pub struct Asker {
    /// The limits.
    config: CompareConfig,
    /// The session, changed at every restart.
    session: u64,
    /// The session's key.
    key: SessionKey,
    /// The part compared now.
    part: Part,
    /// Parts still to compare.
    pending: Vec<Part>,
    /// Both snapshots, once seen: (here, there).
    pins: (Option<[u8; 32]>, Option<[u8; 32]>),
    /// The decoder of this part.
    peeler: Peeler,
    /// The want in flight.
    block: Option<Block>,
    /// The elements found in parts done.
    found: Vec<Found>,
    /// The end, once reached.
    end: Option<CompareEnd>,
    /// The counts.
    stats: CompareStats,
}

impl Asker {
    /// An asker for session `session`: a number the teller has not seen from this asker.
    #[must_use]
    pub fn new(config: CompareConfig, session: u64) -> Asker {
        let key = SessionKey::new(session);
        Asker {
            config,
            session,
            key,
            part: Part::WHOLE,
            pending: Vec::new(),
            pins: (None, None),
            peeler: Peeler::new(key, budget(&config)),
            block: None,
            found: Vec::new(),
            end: None,
            stats: CompareStats::default(),
        }
    }

    /// The end, once reached.
    #[must_use]
    pub fn end(&self) -> Option<CompareEnd> {
        self.end
    }

    /// The counts.
    #[must_use]
    pub fn stats(&self) -> CompareStats {
        self.stats
    }

    /// The difference found, once decoded; empty before.
    #[must_use]
    pub fn found(&self) -> &[Found] {
        if self.end == Some(CompareEnd::Decoded) {
            &self.found
        } else {
            &[]
        }
    }

    /// The want to send now, if any: a new range, or the missing cells of one sent long ago.
    pub fn poll(&mut self, now: u64, local: &dyn ElementSource) -> Option<Want> {
        if self.end.is_some() {
            return None;
        }
        let here = local.snapshot();
        if self.pins.0.is_some_and(|pinned| pinned != here) {
            self.restart();
        }
        self.pins.0 = Some(here);
        if self.block.is_some() {
            return self.resend(now);
        }
        self.open_block(now, local)
    }

    /// Takes cells told by the teller. Cells of another session, part or snapshot are left.
    pub fn on_symbols(&mut self, symbols: &Symbols) {
        if self.end.is_some() || symbols.session != self.session || symbols.part != self.part {
            return;
        }
        if self.pins.1.is_some_and(|pinned| pinned != symbols.snapshot) {
            self.restart();
            return;
        }
        self.pins.1 = Some(symbols.snapshot);
        let Some(block) = self.block.as_mut() else {
            return;
        };
        let mut fresh: u64 = 0;
        for (cell, offset) in symbols.cells.iter().zip(0_u64..) {
            let index = symbols.start.checked_add(offset);
            let Some(position) = index.and_then(|index| block.range.position(index)) else {
                continue;
            };
            let local = block.local.get(position).copied().unwrap_or(Cell::EMPTY);
            if let Some(slot @ None) = block.remote.get_mut(position) {
                *slot = Some(cell.minus(&local));
                fresh = fresh.saturating_add(1);
            }
        }
        self.stats.cells_received = self.stats.cells_received.saturating_add(fresh);
        while self.feed_one() {}
    }

    /// Opens the next want of this part.
    fn open_block(&mut self, now: u64, local: &dyn ElementSource) -> Option<Want> {
        let taken = u32::try_from(self.peeler.len()).unwrap_or(u32::MAX);
        let room = self.config.cells_max.saturating_sub(taken);
        let count = taken
            .checked_div(2)
            .unwrap_or(0)
            .max(self.config.first_block)
            .min(self.config.block_max)
            .min(room)
            .max(1);
        let range = Range {
            start: u64::from(taken),
            count,
        };
        let cells = code_range(local, &self.key, self.part, range);
        let slots = cells.len();
        self.block = Some(Block {
            range,
            local: cells,
            remote: vec![None; slots],
            fed: 0,
            asked_at: now,
        });
        self.stats.wants = self.stats.wants.saturating_add(1);
        Some(self.want(range))
    }

    /// The want for the missing cells of the block in flight, when it waited long enough.
    fn resend(&mut self, now: u64) -> Option<Want> {
        let wait = self.config.resend_after_ms;
        let block = self.block.as_mut()?;
        if now < block.asked_at.saturating_add(wait) {
            return None;
        }
        let first = block.remote.iter().position(Option::is_none)?;
        let last = block.remote.iter().rposition(Option::is_none)?;
        block.asked_at = now;
        let start = block.range.start.saturating_add(u64::try_from(first).ok()?);
        let count = u32::try_from(last.saturating_sub(first).saturating_add(1)).ok()?;
        self.stats.resends = self.stats.resends.saturating_add(1);
        Some(self.want(Range { start, count }))
    }

    /// A want of this session and part.
    fn want(&self, range: Range) -> Want {
        Want {
            session: self.session,
            part: self.part,
            range,
        }
    }

    /// Peels the next cell of the block if it came; false when there is nothing more to do.
    fn feed_one(&mut self) -> bool {
        let Some(block) = self.block.as_mut() else {
            return false;
        };
        let Some(cell) = block.remote.get(block.fed).copied().flatten() else {
            if block.fed >= block.remote.len() {
                self.block = None;
            }
            return false;
        };
        block.fed = block.fed.saturating_add(1);
        let _taken = self.peeler.push(cell);
        self.stats.cells_taken = self.stats.cells_taken.saturating_add(1);
        let held = u64::try_from(self.peeler.len()).unwrap_or(u64::MAX);
        self.stats.peak_cells = self.stats.peak_cells.max(held);
        if self.peeler.is_done() {
            self.part_done();
            return false;
        }
        if self.peeler.is_full() {
            self.split();
            return false;
        }
        true
    }

    /// This part is decoded: keeps what it found and goes on with the next part, or ends.
    fn part_done(&mut self) {
        self.found.extend(self.peeler.found());
        if self.found.len() > usize::try_from(self.config.found_max).unwrap_or(usize::MAX) {
            self.end = Some(CompareEnd::TooManyDifferences);
            return;
        }
        match self.pending.pop() {
            Some(part) => self.start_part(part),
            None => self.end = Some(CompareEnd::Decoded),
        }
    }

    /// The difference of this part passed the budget: compares each half alone.
    fn split(&mut self) {
        let deepest = self.config.part_bits_max.min(PART_BITS_MAX);
        let halves = self.part.halves().filter(|(low, _)| low.bits <= deepest);
        let Some((low, high)) = halves else {
            self.end = Some(CompareEnd::TooManyDifferences);
            return;
        };
        self.stats.splits = self.stats.splits.saturating_add(1);
        self.pending.push(high);
        self.start_part(low);
    }

    /// Starts comparing `part` from its first cell.
    fn start_part(&mut self, part: Part) {
        self.part = part;
        self.peeler = Peeler::new(self.key, budget(&self.config));
        self.block = None;
    }

    /// A snapshot changed: everything starts again under the next session.
    fn restart(&mut self) {
        self.stats.restarts = self.stats.restarts.saturating_add(1);
        self.session = self.session.wrapping_add(1);
        self.key = SessionKey::new(self.session);
        self.pins = (None, None);
        self.pending.clear();
        self.found.clear();
        self.start_part(Part::WHOLE);
    }
}

/// The budget of cells and elements of one part.
fn budget(config: &CompareConfig) -> usize {
    usize::try_from(config.cells_max.max(1)).unwrap_or(usize::MAX)
}

/// What the teller counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TellerStats {
    /// Cells sent.
    pub cells_sent: u64,
    /// Passes over the set.
    pub passes: u64,
}

/// The block the teller made last, kept to answer a want again without a pass.
#[derive(Clone, Debug)]
struct Made {
    /// The want's session and part, and the snapshot.
    key: (u64, Part, [u8; 32]),
    /// The cells made.
    range: Range,
    /// The cells.
    cells: Vec<Cell>,
}

impl Made {
    /// The cells of `range`, when this block holds all of them.
    fn slice(&self, range: Range) -> Option<Vec<Cell>> {
        let offset = self.range.position(range.start)?;
        if range.end() > self.range.end() {
            return None;
        }
        let count = usize::try_from(range.count).ok()?;
        Some(
            self.cells
                .iter()
                .skip(offset)
                .take(count)
                .copied()
                .collect(),
        )
    }
}

/// The engine that tells: it answers wants from its set, and keeps only its last block.
#[derive(Clone, Debug, Default)]
pub struct Teller {
    /// The last block made.
    made: Option<Made>,
    /// The counts.
    stats: TellerStats,
}

impl Teller {
    /// The counts.
    #[must_use]
    pub fn stats(&self) -> TellerStats {
        self.stats
    }

    /// The frames that answer `want`, at most `block_max` cells in frames of
    /// `FRAME_CELLS_MAX`.
    pub fn answer(
        &mut self,
        want: &Want,
        source: &dyn ElementSource,
        block_max: u32,
    ) -> Vec<Symbols> {
        if !want.part.is_valid() {
            return Vec::new();
        }
        let snapshot = source.snapshot();
        let range = Range {
            start: want.range.start,
            count: want.range.count.min(block_max),
        };
        let cells = self.cells(want, (snapshot, range), source);
        let sent = u64::try_from(cells.len()).unwrap_or(u64::MAX);
        self.stats.cells_sent = self.stats.cells_sent.saturating_add(sent);
        let per_frame = usize::try_from(FRAME_CELLS_MAX).unwrap_or(1);
        let mut start = range.start;
        let mut frames = Vec::new();
        for chunk in cells.chunks(per_frame) {
            frames.push(Symbols {
                session: want.session,
                part: want.part,
                snapshot,
                start,
                cells: chunk.to_vec(),
            });
            start = start.saturating_add(u64::from(FRAME_CELLS_MAX));
        }
        frames
    }

    /// The cells of `range`: from the last block when it holds them, else from a new pass.
    fn cells(
        &mut self,
        want: &Want,
        (snapshot, range): ([u8; 32], Range),
        source: &dyn ElementSource,
    ) -> Vec<Cell> {
        let key = (want.session, want.part, snapshot);
        let kept = self.made.as_ref().filter(|made| made.key == key);
        if let Some(cells) = kept.and_then(|made| made.slice(range)) {
            return cells;
        }
        self.stats.passes = self.stats.passes.saturating_add(1);
        let cells = code_range(source, &SessionKey::new(want.session), want.part, range);
        self.made = Some(Made {
            key,
            range,
            cells: cells.clone(),
        });
        cells
    }
}
