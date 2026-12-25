//! The intake: scans of the index fill the repair and check queues, and the scheduler moves
//! objects from every queue into the window, each with a fetch of its record (guarantee 8).

use crate::archive::state::{Expect, Owner, ScanState, State};
use crate::archive::stepper::Stepper;
use crate::base::ids::ObjectId;
use crate::base::units::{DurationMs, TimeMs};
use crate::model::answer::WishAnswer;
use crate::model::event::EventKind;
use crate::model::object::ObjectRecord;
use crate::model::outcome::{Failure, WorkClass};
use crate::model::wish::{ScanOrder, WishKind};
use crate::plan::job::{Action, Entry};
use crate::plan::queue::{Bounded, Slot};

/// Moves objects into the window while it has room, one scheduler turn each.
pub fn dispatch(st: &mut Stepper<'_>) {
    let room = st
        .state
        .window
        .capacity()
        .saturating_sub(st.state.window.len());
    for _ in 0..room {
        let flags = WorkClass::ALL.map(|class| has_work(st.state, class));
        let ready = |class: WorkClass| flags.get(State::class_index(class)).copied() == Some(true);
        let Some(class) = st.state.scheduler.next(&ready) else {
            return;
        };
        take_one(st, class);
    }
}

/// True when the class's front object can come in: it has no fact still uncommitted outside
/// the window, so the index's record of it is whole.
fn has_work(state: &State, class: WorkClass) -> bool {
    let front = match class {
        WorkClass::New => {
            return !state.queues.incoming.is_empty();
        }
        WorkClass::Person => state.queues.person.front(),
        WorkClass::Repair => state.queues.repair.front(),
        WorkClass::Check => state.queues.check.front(),
    };
    front.is_some_and(|slot| state.window.contains(slot.object) || !state.uncommitted(slot.object))
}

/// Takes the front of a class's queue into the window.
fn take_one(st: &mut Stepper<'_>, class: WorkClass) {
    let (object, since, turn, record, incoming) = match class {
        WorkClass::New => {
            let Some(slot) = st.state.queues.incoming.pop() else {
                return;
            };
            let offer = &slot.incoming;
            let mut record = ObjectRecord::new(offer.object, offer.size, offer.derived_from);
            record.foreign.clone_from(&offer.foreign);
            (
                offer.object,
                slot.since,
                slot.turn,
                record,
                Some(slot.incoming),
            )
        }
        WorkClass::Person | WorkClass::Repair | WorkClass::Check => {
            let Some(slot) = queue_of(st.state, class).pop() else {
                return;
            };
            let record = ObjectRecord::new(slot.object, Default::default(), None);
            (slot.object, slot.since, slot.turn, record, None)
        }
    };
    note_wait(st, class, since, turn);
    if st.state.window.contains(object) {
        return;
    }
    let wish = st.wish(
        WishKind::Fetch { object },
        Owner::Object(object),
        Expect::Fetch,
    );
    let mut entry = Entry::loading(class, record, wish);
    entry.incoming = incoming;
    st.state.window.insert(object, entry);
}

/// The queue of a class other than new work.
fn queue_of(state: &mut State, class: WorkClass) -> &mut Bounded<Slot> {
    match class {
        WorkClass::Person => &mut state.queues.person,
        WorkClass::Repair => &mut state.queues.repair,
        WorkClass::Check | WorkClass::New => &mut state.queues.check,
    }
}

/// Keeps the longest wait of the class.
fn note_wait(st: &mut Stepper<'_>, class: WorkClass, since: TimeMs, turn: u64) {
    let index = State::class_index(class);
    let turns = st.state.scheduler.turn().saturating_sub(turn);
    let waited: DurationMs = st.now().since(since);
    let waits = &mut st.state.waits;
    if let Some(most) = waits.turns_max.get_mut(index) {
        *most = (*most).max(turns);
    }
    if let Some(most) = waits.time_max.get_mut(index) {
        *most = (*most).max(waited);
    }
    if let Some(served) = waits.served.get_mut(index) {
        *served = served.saturating_add(1);
    }
}

/// The index answered with an object's record.
pub fn on_fetched(st: &mut Stepper<'_>, entry: &mut Entry, answer: &WishAnswer) {
    entry.loaded = true;
    let object = entry.record.object;
    match (answer, entry.incoming.is_some()) {
        (WishAnswer::Fetched(Some(_)), true) => {
            entry.incoming = None;
            entry.finished = true;
            st.emit(EventKind::AlreadyAccepted { object });
        }
        (WishAnswer::Fetched(Some(record)), false) => entry.record = record.clone(),
        (WishAnswer::Fetched(None), true) => {}
        (WishAnswer::Fetched(None), false) => {
            entry.finished = true;
            st.failure(Failure::UnknownObject { object });
        }
        (_, offered) => {
            entry.finished = true;
            if offered {
                entry.incoming = None;
                st.emit(EventKind::NotAccepted { object });
            }
        }
    }
    entry.action = Action::Idle;
}

/// Asks the index for more objects to repair and to check, when their queues have room.
pub fn scan(st: &mut Stepper<'_>) {
    for order in [ScanOrder::Repair, ScanOrder::Check] {
        let (scan, free) = match order {
            ScanOrder::Repair => (st.state.repair_scan, st.state.queues.repair.free()),
            ScanOrder::Check => (st.state.check_scan, st.state.queues.check.free()),
            ScanOrder::Place { .. } => continue,
        };
        if scan.wish.is_some() || free == 0 || !scan.idle_until.has_come(st.now()) {
            continue;
        }
        let batch = st.settings.values().scan_batch_max;
        let limit = u32::try_from(batch.min(u64::try_from(free).unwrap_or(0))).unwrap_or(1);
        let after = if order == ScanOrder::Check {
            scan.cursor
        } else {
            None
        };
        let as_of = st.now();
        let at_places = st.state.attached();
        let kind = WishKind::Scan {
            order,
            after,
            limit,
            as_of,
            at_places,
        };
        let wish = st.wish(kind, Owner::Scan(order), Expect::Scan);
        scan_state(st.state, order).wish = Some(wish);
    }
}

/// The state of a scan.
fn scan_state(state: &mut State, order: ScanOrder) -> &mut ScanState {
    match order {
        ScanOrder::Repair => &mut state.repair_scan,
        ScanOrder::Check => &mut state.check_scan,
        ScanOrder::Place { place, .. } => {
            &mut state.presence.entry(place).or_default().request_scan
        }
    }
}

/// A scan was answered: its objects are queued unless queued or in the window already.
pub fn on_scanned(st: &mut Stepper<'_>, order: ScanOrder, answer: &WishAnswer) {
    let idle = DurationMs(st.settings.values().scan_idle_ms);
    let pause_end = st.now().after(idle);
    let now = st.now();
    scan_state(st.state, order).wish = None;
    let WishAnswer::Scanned { objects, end } = answer else {
        scan_state(st.state, order).idle_until = pause_end;
        return;
    };
    let queued = enqueue(st, order, objects);
    let scan = scan_state(st.state, order);
    if order == ScanOrder::Check {
        scan.cursor = if *end { None } else { objects.last().copied() };
    }
    let more = order == ScanOrder::Check && !*end && queued > 0;
    scan.idle_until = if more { now } else { pause_end };
}

/// Queues the objects of a scan; the number queued. A place's request goes to a person's
/// requests.
fn enqueue(st: &mut Stepper<'_>, order: ScanOrder, objects: &[ObjectId]) -> u64 {
    let (now, turn) = (st.now(), st.state.scheduler.turn());
    let state: &mut State = st.state;
    let mut queued: u64 = 0;
    for object in objects {
        let queue = match order {
            ScanOrder::Repair => &state.queues.repair,
            ScanOrder::Check => &state.queues.check,
            ScanOrder::Place { .. } => &state.queues.person,
        };
        if state.window.contains(*object) || queue.iter().any(|slot| slot.object == *object) {
            continue;
        }
        let slot = Slot {
            object: *object,
            since: now,
            turn,
        };
        let queue = match order {
            ScanOrder::Repair => &mut state.queues.repair,
            ScanOrder::Check => &mut state.queues.check,
            ScanOrder::Place { .. } => &mut state.queues.person,
        };
        if queue.push(slot).is_err() {
            break;
        }
        queued = queued.saturating_add(1);
    }
    queued
}
