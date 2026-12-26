//! The chain this engine writes. Facts wait in a bounded batch; one record is in flight at a
//! time, sent to every attached place, and is committed when enough places hold it. Its number
//! is one more than the largest number seen from any writer: a logical clock.

use std::collections::{BTreeMap, BTreeSet};

use crate::base::hash::ChainHash;
use crate::base::ids::PlaceId;
use crate::base::units::{RecordNo, TimeMs, WishId};
use crate::model::fact::Fact;
use crate::model::record::{JournalRecord, Link, SealedRecord};

/// The record in flight.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flight {
    /// The facts of the batch, as the commit gives them out.
    pub facts: Vec<Fact>,
    /// The sealed record.
    pub sealed: SealedRecord,
    /// Its bytes on disk.
    pub bytes: Vec<u8>,
    /// Places that must hold it before it counts.
    pub needed: u64,
    /// Places that hold it.
    pub acks: BTreeSet<PlaceId>,
    /// Appends in flight, by wish.
    pub sent: BTreeMap<WishId, PlaceId>,
    /// Not sent again before this moment, after an append failed (a full place, say).
    pub retry_after: TimeMs,
    /// Rounds of appends of this record in which a place refused, for the back-off.
    pub failed: u32,
}

/// The chain of one writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    writer: PlaceId,
    head: Option<Link>,
    clock: RecordNo,
    pending: Vec<Fact>,
    flight: Option<Flight>,
}

impl Chain {
    /// An empty chain for `writer`.
    #[must_use]
    pub fn new(writer: PlaceId) -> Chain {
        Chain {
            writer,
            head: None,
            clock: RecordNo(0),
            pending: Vec::new(),
            flight: None,
        }
    }

    /// The writer.
    #[must_use]
    pub fn writer(&self) -> PlaceId {
        self.writer
    }

    /// The last committed record of this writer.
    #[must_use]
    pub fn head(&self) -> Option<Link> {
        self.head
    }

    /// Takes a record read at opening: the clock moves past it, and the head follows this
    /// writer's records.
    pub fn observe(&mut self, sealed: &SealedRecord) {
        self.clock = self.clock.max(sealed.record.number);
        if sealed.record.writer == self.writer {
            self.head = Some(sealed.link());
        }
    }

    /// Moves the clock past `number`, for records held by a stop.
    pub fn observe_number(&mut self, number: RecordNo) {
        self.clock = self.clock.max(number);
    }

    /// Writes from now on under a new writer, after a person resumed a stopped merge.
    pub fn resume(&mut self, writer: PlaceId) {
        self.writer = writer;
        self.head = None;
    }

    /// The facts waiting for a record.
    #[must_use]
    pub fn pending_count(&self) -> u64 {
        u64::try_from(self.pending.len()).unwrap_or(u64::MAX)
    }

    /// The facts waiting, for checks.
    #[must_use]
    pub fn pending(&self) -> &[Fact] {
        &self.pending
    }

    /// Adds a fact to the batch. The caller keeps the batch within its budget.
    pub fn add(&mut self, fact: Fact) {
        self.pending.push(fact);
    }

    /// The record in flight.
    #[must_use]
    pub fn flight(&self) -> Option<&Flight> {
        self.flight.as_ref()
    }

    /// The record in flight, to count answers.
    pub fn flight_mut(&mut self) -> Option<&mut Flight> {
        self.flight.as_mut()
    }

    /// Seals the next record from at most `batch_max` pending facts, when none is in flight.
    pub fn seal_next(
        &mut self,
        (now, batch_max, needed): (TimeMs, u64, u64),
        hasher: &dyn ChainHash,
    ) -> Option<&Flight> {
        if self.flight.is_some() || self.pending.is_empty() {
            return None;
        }
        let take = usize::try_from(batch_max)
            .unwrap_or(usize::MAX)
            .min(self.pending.len());
        let rest = self.pending.split_off(take);
        let facts = std::mem::replace(&mut self.pending, rest);
        let number = self.clock.next();
        let record = JournalRecord {
            number,
            writer: self.writer,
            previous: self.head,
            at: now,
            facts: facts.clone(),
        };
        let sealed = SealedRecord::seal(record, hasher);
        let bytes = sealed.to_bytes();
        self.clock = number;
        self.flight = Some(Flight {
            facts,
            sealed,
            bytes,
            needed,
            acks: BTreeSet::new(),
            sent: BTreeMap::new(),
            retry_after: TimeMs(0),
            failed: 0,
        });
        self.flight.as_ref()
    }

    /// True when the record in flight is held by enough places.
    #[must_use]
    pub fn is_held(&self) -> bool {
        self.flight
            .as_ref()
            .is_some_and(|flight| u64::try_from(flight.acks.len()).unwrap_or(0) >= flight.needed)
    }

    /// Commits the record in flight: it becomes the head.
    pub fn commit(&mut self) -> Option<Flight> {
        let flight = self.flight.take()?;
        self.head = Some(flight.sealed.link());
        Some(flight)
    }
}
