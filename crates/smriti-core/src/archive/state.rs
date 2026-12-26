//! The archive's state in memory: fixed tables sized at start (DESIGN.md, "State held in
//! memory"). Everything else lives in the files and the index, and is asked for by wish.

use std::collections::BTreeMap;

use crate::archive::comparing::CompareRun;
use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{DurationMs, Epoch, RecordNo, Seq, TimeMs, WishId};
use crate::journal::chain::Chain;
use crate::journal::merge::Merge;
use crate::model::compare::PeerId;
use crate::model::event::Stop;
use crate::model::outcome::WorkClass;
use crate::model::places::PlaceTable;
use crate::model::settings::Settings;
use crate::model::wish::ScanOrder;
use crate::plan::queue::{Bounded, IncomingSlot, Slot};
use crate::plan::scheduler::Scheduler;
use crate::plan::window::Window;

/// What the archive knows of a place's reachability, in this run only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Presence {
    /// True while reachable.
    pub attached: bool,
    /// The holder's boot number when it last attached.
    pub boot: Option<u64>,
    /// The place's journal holds every record of this writer up to this number.
    pub journal_through: RecordNo,
    /// A shipping of records in flight.
    pub ship: Option<WishId>,
    /// No shipping before this moment, after one failed.
    pub ship_after: TimeMs,
    /// True once its old temporary files were cleaned in this run.
    pub cleaned: bool,
    /// When a person last asked for every copy here to be checked, in this run.
    pub check_requested: Option<TimeMs>,
    /// The scan that brings in the objects of that request.
    pub request_scan: ScanState,
    /// True once that scan has given every object.
    pub request_scanned: bool,
}

/// Who waits for a wish's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The work on an object.
    Object(ObjectId),
    /// The record in flight, at a place.
    Append(PlaceId),
    /// A shipping of records to a place, up to a number.
    Ship(PlaceId, RecordNo),
    /// A scan of the index.
    Scan(ScanOrder),
    /// The reading of the journals at opening.
    Read,
    /// The cleaning of a place's old temporary files.
    Clean(PlaceId),
    /// A page of a comparison with another engine.
    Compare(PeerId),
    /// A pull of an object from another engine.
    Pull(PeerId),
}

/// The answers a wish can have, besides `Failed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Expect {
    /// `Done`.
    Done,
    /// `Published`, `AlreadyThere` or `Mismatch`.
    Publish,
    /// `Hashed` or `NotFound`.
    Hash,
    /// `Held`.
    Hold,
    /// `Removed`.
    Remove,
    /// `Scanned`.
    Scan,
    /// `Fetched`.
    Fetch,
    /// `Compared`.
    Compare,
}

/// A wish in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InFlight {
    /// Who waits.
    pub owner: Owner,
    /// What answers fit.
    pub expect: Expect,
    /// When it is given up.
    pub deadline: TimeMs,
}

/// A scan's state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanState {
    /// The scan in flight.
    pub wish: Option<WishId>,
    /// No new scan before this moment.
    pub idle_until: TimeMs,
    /// The check order's cursor.
    pub cursor: Option<ObjectId>,
}

/// The queues of every class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Queues {
    /// New work.
    pub incoming: Bounded<IncomingSlot>,
    /// A person's requests.
    pub person: Bounded<Slot>,
    /// Repair.
    pub repair: Bounded<Slot>,
    /// Routine checks.
    pub check: Bounded<Slot>,
}

/// The longest waits seen, per class in the order of `WorkClass::ALL`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitStats {
    /// The most scheduler turns an item waited in its queue.
    pub turns_max: [u64; 4],
    /// The longest time an item waited in its queue.
    pub time_max: [DurationMs; 4],
    /// Items served.
    pub served: [u64; 4],
}

/// The state of a running archive.
#[derive(Clone, Debug)]
pub struct State {
    /// The latest moment.
    pub now: TimeMs,
    /// This run.
    pub epoch: Epoch,
    /// The last event number.
    pub seq: Seq,
    /// Wishes made in this run.
    pub wishes_made: u64,
    /// True while the journals are read.
    pub reading: bool,
    /// The stop for a person, if any.
    pub stop: Option<Stop>,
    /// The declared tree and places.
    pub places: PlaceTable,
    /// Reachability, by place.
    pub presence: BTreeMap<PlaceId, Presence>,
    /// The chain this engine writes.
    pub chain: Chain,
    /// The merge at opening.
    pub merge: Merge,
    /// The queues.
    pub queues: Queues,
    /// The scheduler.
    pub scheduler: Scheduler,
    /// The window.
    pub window: Window,
    /// Wishes in flight.
    pub flights: BTreeMap<WishId, InFlight>,
    /// The repair scan.
    pub repair_scan: ScanState,
    /// The check scan.
    pub check_scan: ScanState,
    /// The longest waits.
    pub waits: WaitStats,
    /// The comparison with another engine, while one runs.
    pub compare: Option<CompareRun>,
    /// Copies a host asked to have checked (object, place, asked at), bounded by the person's
    /// queue; each leaves when its check is answered.
    pub copy_requests: Bounded<(ObjectId, PlaceId, TimeMs)>,
}

impl State {
    /// A state for a new run, with every table sized now.
    #[must_use]
    pub fn new(settings: &Settings, now: TimeMs, epoch: Epoch) -> State {
        let values = settings.values();
        State {
            now,
            epoch,
            seq: Seq(0),
            wishes_made: 0,
            reading: true,
            stop: None,
            places: PlaceTable::default(),
            presence: BTreeMap::new(),
            chain: Chain::new(values.writer),
            merge: Merge::default(),
            queues: Queues {
                incoming: Bounded::new(values.incoming_slots_max),
                person: Bounded::new(values.queue_slots_max),
                repair: Bounded::new(values.queue_slots_max),
                check: Bounded::new(values.queue_slots_max),
            },
            scheduler: Scheduler::new(values.shares),
            window: Window::new(values.window_entries_max),
            flights: BTreeMap::new(),
            repair_scan: ScanState::default(),
            check_scan: ScanState::default(),
            waits: WaitStats::default(),
            compare: None,
            copy_requests: Bounded::new(values.queue_slots_max),
        }
    }

    /// True once the journals are merged and no stop waits for a person.
    #[must_use]
    pub fn is_running(&self) -> bool {
        !self.reading && self.stop.is_none()
    }

    /// True while the place is reachable.
    #[must_use]
    pub fn is_attached(&self, place: PlaceId) -> bool {
        self.presence
            .get(&place)
            .is_some_and(|presence| presence.attached)
    }

    /// The attached places, by id.
    #[must_use]
    pub fn attached(&self) -> Vec<PlaceId> {
        self.presence
            .iter()
            .filter(|(_, presence)| presence.attached)
            .map(|(place, _)| *place)
            .collect()
    }

    /// True when a fact about the object is not committed yet (pending or in flight).
    #[must_use]
    pub fn uncommitted(&self, object: ObjectId) -> bool {
        let in_flight = self
            .chain
            .flight()
            .is_some_and(|flight| has_fact_about(&flight.facts, object));
        in_flight || has_fact_about(self.chain.pending(), object)
    }

    /// The index of a class in `WorkClass::ALL`.
    #[must_use]
    pub fn class_index(class: WorkClass) -> usize {
        WorkClass::ALL
            .iter()
            .position(|each| *each == class)
            .unwrap_or(0)
    }
}

/// True when one of `facts` is about `object`.
fn has_fact_about(facts: &[crate::model::fact::Fact], object: ObjectId) -> bool {
    facts.iter().any(|fact| fact.object() == Some(object))
}
