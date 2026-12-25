//! The work on one object in the window: what it waits for, and the state of a write or a
//! removal under way. An object has at most one wish in flight.

use crate::base::ids::PlaceId;
use crate::base::units::{DurationMs, TimeMs, WishId};
use crate::model::command::Incoming;
use crate::model::object::ObjectRecord;
use crate::model::outcome::WorkClass;
use crate::model::wish::Source;

/// The steps of the safe-write recipe, in order (guarantee 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStage {
    /// Bytes into a new temporary file.
    Temp,
    /// The temporary file flushed.
    SyncFile,
    /// The final name given without replacing.
    Publish,
    /// The folder flushed.
    SyncFolder,
    /// The copy read back and hashed.
    ReadBack,
}

/// A write under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteJob {
    /// The place written.
    pub place: PlaceId,
    /// Where the bytes come from.
    pub source: Source,
    /// The stage whose wish is in flight.
    pub stage: WriteStage,
    /// The `WriteTemp` wish, which names the temporary file.
    pub temp: WishId,
    /// When the read-back began.
    pub read_at: TimeMs,
}

/// A hold granted to a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldGrant {
    /// When the hold was asked: it began no earlier.
    pub sent: TimeMs,
    /// The duration granted, on the holder's clock.
    pub duration: DurationMs,
    /// The holder's boot number then.
    pub boot: u64,
}

/// One witness of a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Witness {
    /// The place.
    pub place: PlaceId,
    /// Its hold, for a place that can hold.
    pub hold: Option<HoldGrant>,
    /// True once a check begun after its hold (or, for a place that cannot hold, begun in this
    /// removal) found the copy intact.
    pub checked: bool,
}

/// A removal under way (guarantee 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalJob {
    /// The place whose copy is removed.
    pub place: PlaceId,
    /// The witnesses chosen.
    pub witnesses: Vec<Witness>,
    /// Times its holds ran out or became unknown and were asked again.
    pub rounds: u64,
}

impl RemovalJob {
    /// A hold was asked of the witness at `place`: whatever it held and checked before no
    /// longer counts (a round, when it had a hold), so the check that counts begins after it.
    pub fn hold_asked(&mut self, place: PlaceId) {
        let mut had = false;
        for witness in self.witnesses.iter_mut().filter(|w| w.place == place) {
            had |= witness.hold.is_some();
            witness.hold = None;
            witness.checked = false;
        }
        if had {
            self.rounds = self.rounds.saturating_add(1);
        }
    }

    /// The witness at `place` granted a hold: a check from before it no longer counts.
    pub fn hold_taken(&mut self, place: PlaceId, grant: HoldGrant) {
        for witness in self.witnesses.iter_mut().filter(|w| w.place == place) {
            witness.hold = Some(grant);
            witness.checked = false;
        }
    }

    /// The holder at `place` restarted: its holds are unknown, and its check no longer counts.
    /// True when the removal had a witness there.
    pub fn holds_lost(&mut self, place: PlaceId) -> bool {
        let mut used = false;
        for witness in self.witnesses.iter_mut().filter(|w| w.place == place) {
            witness.hold = None;
            witness.checked = false;
            used = true;
        }
        if used {
            self.rounds = self.rounds.saturating_add(1);
        }
        used
    }
}

/// True when the copy at `place` is a journaled witness of another removal of the object: it
/// is not removed while that removal is open. Defence in depth: with one writer, approvals run
/// in order and one at a time, and a removal's witness records go when it ends, so this cannot
/// be reached; it keeps the rule if that ever changes (REQ-REMOVE-008).
#[must_use]
pub fn witness_of_open_removal(record: &ObjectRecord, place: PlaceId) -> bool {
    record
        .witnesses
        .iter()
        .any(|(witness, _)| *witness == place)
}

/// Why a check is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckPurpose {
    /// A routine check.
    Routine,
    /// A witness of a removal.
    Witness,
}

/// What the object waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Its record from the index.
    Loading {
        /// The wish.
        wish: WishId,
    },
    /// Nothing: the next action is decided.
    Idle,
    /// A step of a write.
    Write {
        /// The wish.
        wish: WishId,
        /// The write.
        job: WriteJob,
    },
    /// A check.
    Check {
        /// The wish.
        wish: WishId,
        /// The place.
        place: PlaceId,
        /// When it began.
        started: TimeMs,
        /// Why.
        purpose: CheckPurpose,
    },
    /// A damaged copy moved aside.
    SetAside {
        /// The wish.
        wish: WishId,
        /// The place.
        place: PlaceId,
    },
    /// A hold asked of a witness.
    Hold {
        /// The wish.
        wish: WishId,
        /// The place.
        place: PlaceId,
        /// When it was asked.
        sent: TimeMs,
    },
    /// The removal itself.
    Remove {
        /// The wish.
        wish: WishId,
        /// The place.
        place: PlaceId,
        /// The last moment its holds cover.
        not_after: TimeMs,
    },
}

impl Action {
    /// The wish in flight, if any.
    #[must_use]
    pub const fn wish(&self) -> Option<WishId> {
        match self {
            Action::Idle => None,
            Action::Loading { wish }
            | Action::Write { wish, .. }
            | Action::Check { wish, .. }
            | Action::SetAside { wish, .. }
            | Action::Hold { wish, .. }
            | Action::Remove { wish, .. } => Some(*wish),
        }
    }
}

/// One object in the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The class that brought it in.
    pub class: WorkClass,
    /// What is known of it: the index's record with this stay's facts applied.
    pub record: ObjectRecord,
    /// The offer, for an object not accepted yet.
    pub incoming: Option<Incoming>,
    /// True once the index answered with its record (or said it has none).
    pub loaded: bool,
    /// What it waits for.
    pub action: Action,
    /// Its facts not yet committed.
    pub pending_facts: u64,
    /// Places given up in this stay.
    pub failed_places: Vec<PlaceId>,
    /// Places where this stay saw damage itself, by a check or a read-back: only these are
    /// moved aside, so a copy that came back whole is never moved.
    pub damage_seen: Vec<PlaceId>,
    /// Missing copies checked again in this stay, for want of a verified copy to repair from.
    pub rechecked: Vec<PlaceId>,
    /// Writes started at the current target in this stay.
    pub attempts: u64,
    /// A removal under way.
    pub removal: Option<RemovalJob>,
    /// True while the object's first copy is stored and its receipt waits for the commit.
    pub accepting: bool,
    /// True once nothing is left to do in this stay; it leaves when its facts are committed.
    pub finished: bool,
}

impl Entry {
    /// A new entry waiting for its record.
    #[must_use]
    pub fn loading(class: WorkClass, record: ObjectRecord, wish: WishId) -> Entry {
        Entry {
            class,
            record,
            incoming: None,
            loaded: false,
            action: Action::Loading { wish },
            pending_facts: 0,
            failed_places: Vec::new(),
            damage_seen: Vec::new(),
            rechecked: Vec::new(),
            attempts: 0,
            removal: None,
            accepting: false,
            finished: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::ids::ObjectId;
    use crate::base::units::ByteCount;

    fn place(n: u8) -> PlaceId {
        PlaceId([n; 16])
    }

    fn grant() -> HoldGrant {
        HoldGrant {
            sent: TimeMs(10),
            duration: DurationMs(600_000),
            boot: 1,
        }
    }

    /// A removal at place 1 whose witness at place 2 is held and checked.
    fn held_and_checked() -> RemovalJob {
        RemovalJob {
            place: place(1),
            witnesses: vec![Witness {
                place: place(2),
                hold: Some(grant()),
                checked: true,
            }],
            rounds: 0,
        }
    }

    // covers: REQ-REMOVE-009
    #[test]
    fn asking_a_hold_again_forgets_the_check() {
        let mut job = held_and_checked();
        job.hold_asked(place(2));
        assert_eq!(job.witnesses[0].hold, None);
        assert!(
            !job.witnesses[0].checked,
            "a check from before the new hold counts no more"
        );
        assert_eq!(job.rounds, 1);
    }

    // covers: REQ-REMOVE-009
    #[test]
    fn a_hold_granted_forgets_the_check() {
        let mut job = held_and_checked();
        job.hold_taken(place(2), grant());
        assert_eq!(job.witnesses[0].hold, Some(grant()));
        assert!(
            !job.witnesses[0].checked,
            "a check from before the hold counts no more"
        );
    }

    // covers: REQ-REMOVE-009
    #[test]
    fn a_holder_restart_forgets_the_hold_and_the_check() {
        let mut job = held_and_checked();
        assert!(job.holds_lost(place(2)));
        assert_eq!(job.witnesses[0].hold, None);
        assert!(
            !job.witnesses[0].checked,
            "a check of a restarted holder counts no more"
        );
        assert!(!job.holds_lost(place(3)), "no witness there");
    }

    // covers: REQ-REMOVE-008
    #[test]
    fn a_witness_copy_of_an_open_removal_is_refused() {
        let mut record = ObjectRecord::new(ObjectId([7; 32]), ByteCount(1), None);
        record.witnesses.push((place(2), place(1)));
        assert!(witness_of_open_removal(&record, place(2)));
        assert!(!witness_of_open_removal(&record, place(3)));
        assert!(!witness_of_open_removal(&record, place(1)));
    }
}
