//! Bounded queues, one per class. A full queue refuses with a typed answer, never grows
//! (guarantee 10). Within a class, first in is first out, so a scan's order (fewest valid copies
//! first, then the oldest check) is kept and nothing is overtaken for ever.

use std::collections::VecDeque;

use crate::base::ids::ObjectId;
use crate::base::units::TimeMs;
use crate::model::command::Incoming;

/// One queued object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// The object.
    pub object: ObjectId,
    /// When it was queued.
    pub since: TimeMs,
    /// The scheduler's turn when it was queued.
    pub turn: u64,
}

/// One offered object waiting for the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingSlot {
    /// The offer.
    pub incoming: Incoming,
    /// When it was queued.
    pub since: TimeMs,
    /// The scheduler's turn when it was queued.
    pub turn: u64,
}

/// A bounded first-in-first-out queue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bounded<T> {
    slots: VecDeque<T>,
    capacity: usize,
}

impl<T> Bounded<T> {
    /// An empty queue for `capacity` slots, all reserved now.
    #[must_use]
    pub fn new(capacity: u64) -> Bounded<T> {
        let capacity = usize::try_from(capacity).unwrap_or(usize::MAX);
        Bounded {
            slots: VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Adds at the back.
    ///
    /// # Errors
    /// The value back, when the queue is full.
    pub fn push(&mut self, value: T) -> Result<(), T> {
        if self.slots.len() >= self.capacity {
            return Err(value);
        }
        self.slots.push_back(value);
        Ok(())
    }

    /// Takes from the front.
    pub fn pop(&mut self) -> Option<T> {
        self.slots.pop_front()
    }

    /// The front, not taken.
    #[must_use]
    pub fn front(&self) -> Option<&T> {
        self.slots.front()
    }

    /// The slots, front first.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.slots.iter()
    }

    /// The number of slots used.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// True when no slot is used.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Slots still free.
    #[must_use]
    pub fn free(&self) -> usize {
        self.capacity.saturating_sub(self.slots.len())
    }

    /// Keeps only the slots `keep` says yes to.
    pub fn retain(&mut self, keep: impl FnMut(&T) -> bool) {
        self.slots.retain(keep);
    }
}
