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
