//! What the engine saw: counts of events and failures, and the last few failures, so a run of
//! any length is told in a bounded space.

use std::collections::BTreeMap;

use smriti_core::{EventKind, Failure, ObjectId, Stop};
use smriti_layout::adopted::AdoptSummary;

/// The most failures kept to show.
const RECENT_FAILURES_MAX: usize = 32;
/// The most objects whose waiting removal's reason is kept.
const WAITING_MAX: usize = 4_096;

/// Counts of what happened since the engine opened.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Report {
    /// Commands given to the archive.
    pub steps: u64,
    /// Wishes carried out.
    pub wishes: u64,
    /// Objects offered.
    pub offered: u64,
    /// Objects accepted (their first receipt).
    pub accepted: u64,
    /// Receipts of copies, the first ones included.
    pub receipts: u64,
    /// Objects offered again that were accepted before.
    pub already_accepted: u64,
    /// Objects no place could take.
    pub not_accepted: u64,
    /// Journal records committed in this run.
    pub committed: u64,
    /// Journal records replayed at opening.
    pub replayed: u64,
    /// Removals the edge answered too late.
    pub removals_late: u64,
    /// Faults of the world the archive met.
    pub failures: u64,
    /// The last failures, oldest first.
    pub recent_failures: Vec<Failure>,
    /// The stop of the merge, if it stopped for a person.
    pub stop: Option<Stop>,
    /// Why each object's approved removal waits, as the archive last said; bounded.
    pub removal_waiting: BTreeMap<ObjectId, &'static str>,
}

impl Report {
    /// Counts one event.
    pub fn note(&mut self, kind: &EventKind) {
        let count = match kind {
            EventKind::Receipt { first, .. } => {
                if *first {
                    self.accepted = self.accepted.saturating_add(1);
                }
                &mut self.receipts
            }
            EventKind::AlreadyAccepted { .. } => &mut self.already_accepted,
            EventKind::NotAccepted { .. } => &mut self.not_accepted,
            EventKind::Committed { .. } => &mut self.committed,
            EventKind::Replayed { .. } => &mut self.replayed,
            EventKind::RemovalLate { .. } => &mut self.removals_late,
            EventKind::Stopped(stop) => {
                self.stop = Some(*stop);
                return;
            }
            EventKind::Opened { .. } | EventKind::Resumed { .. } | EventKind::Compared { .. } => {
                return;
            }
        };
        *count = count.saturating_add(1);
    }

    /// Counts a step's failures and keeps the last few.
    pub fn fail(&mut self, failures: &[Failure]) {
        for failure in failures {
            self.failures = self.failures.saturating_add(1);
            if self.recent_failures.len() >= RECENT_FAILURES_MAX {
                let _oldest = self.recent_failures.remove(0);
            }
            self.recent_failures.push(*failure);
            if let Failure::RemovalWaiting { object, reason } = failure {
                if self.removal_waiting.len() >= WAITING_MAX
                    && !self.removal_waiting.contains_key(object)
                {
                    let _oldest = self.removal_waiting.pop_first();
                }
                let _earlier = self.removal_waiting.insert(*object, reason);
            }
        }
    }
}

/// What adopting a tree did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdoptReport {
    /// The walk's counts.
    pub walk: AdoptSummary,
    /// Files offered to the archive.
    pub offered: u64,
    /// Files not offered because their manifest states another hash than the file has: a
    /// mismatch for a person, never accepted silently.
    pub held_back: u64,
    /// Entries of the tree that are not objects (strays, orphan manifests, unreadable files).
    pub not_objects: u64,
}
