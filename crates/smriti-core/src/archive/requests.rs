//! A person's request to check every copy at a place now (`Command::CheckPlace`), for example a
//! removable volume that came back from a drawer. The request is a moment kept for the place in
//! this run: every verified copy there read before it falls due. A scan of the index in the
//! place's order brings the objects in as a person's requests, so they wait in that class's
//! queue under the scheduler's bound (guarantee 8), and each check goes through the ordinary
//! check path: the archive records an intact, damaged or missing copy, never the edge alone.

use crate::archive::commands::running_or_refuse;
use crate::archive::state::{Expect, Owner, Presence};
use crate::archive::stepper::Stepper;
use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{DurationMs, TimeMs};
use crate::ledger::rank::place_check_due;
use crate::model::answer::WishAnswer;
use crate::model::outcome::{Answer, Refused, WorkClass};
use crate::model::wish::{ScanOrder, WishKind};
use crate::plan::job::{Action, Entry};
use crate::plan::queue::Slot;

/// A person asks for every copy at `place` to be checked now. A request made again starts over
/// from the present moment.
pub fn check_place(st: &mut Stepper<'_>, place: PlaceId) {
    if !running_or_refuse(st) {
        return;
    }
    if st.state.places.place(place).is_none() {
        st.answer(Answer::Refused(Refused::UnknownPlace));
        return;
    }
    let now = st.now();
    let presence = st.state.presence.entry(place).or_default();
    presence.check_requested = Some(now);
    presence.request_scanned = false;
    presence.request_scan.cursor = None;
    presence.request_scan.idle_until = now;
}

/// A host asks for the copy of `object` at `place` to be checked now, after a read of it
/// failed: that copy falls due and the object comes in as a person's request. Refused when the
/// place is unknown, or when the person's queue (and so the requests) is full.
pub fn check_copy(st: &mut Stepper<'_>, object: ObjectId, place: PlaceId) {
    if !running_or_refuse(st) {
        return;
    }
    if st.state.places.place(place).is_none() {
        st.answer(Answer::Refused(Refused::UnknownPlace));
        return;
    }
    let (now, turn) = (st.now(), st.state.scheduler.turn());
    let asked = st
        .state
        .copy_requests
        .iter()
        .any(|(each, at, _)| *each == object && *at == place);
    if !asked && st.state.copy_requests.push((object, place, now)).is_err() {
        st.answer(Answer::Refused(Refused::QueueFull(WorkClass::Person)));
        return;
    }
    if !take_one(st, object, now, turn) {
        st.state
            .copy_requests
            .retain(|(each, at, _)| !(*each == object && *at == place));
        st.answer(Answer::Refused(Refused::QueueFull(WorkClass::Person)));
    }
}

/// The object left the window: every request for its copies ends, whether its check came or
/// could not (the object unknown or withdrawn, no copy there, the copy removed, the place away,
/// the check failed). The routine check finds what a request could not.
pub fn object_left(st: &mut Stepper<'_>, object: ObjectId) {
    st.state
        .copy_requests
        .retain(|(each, _, _)| *each != object);
}

/// The place went away: the requests for its copies end.
pub fn place_away(st: &mut Stepper<'_>, place: PlaceId) {
    st.state.copy_requests.retain(|(_, at, _)| *at != place);
}

/// A host's request for one copy is answered: it leaves the requests.
pub fn copy_checked(st: &mut Stepper<'_>, object: ObjectId, place: PlaceId) {
    st.state
        .copy_requests
        .retain(|(each, at, _)| !(*each == object && *at == place));
}

/// A usable place where a person's request makes the object's copy due.
pub fn requested_check(st: &Stepper<'_>, entry: &Entry) -> Option<PlaceId> {
    let object = entry.record.object;
    let asked = st
        .state
        .copy_requests
        .iter()
        .filter(|(each, _, _)| *each == object)
        .map(|(_, place, at)| (*place, *at))
        .find(|(place, at)| {
            crate::archive::planner::usable(st, entry, *place)
                && place_check_due(&entry.record, *place, *at)
        });
    if let Some((place, _)) = asked {
        return Some(place);
    }
    entry
        .record
        .copies
        .iter()
        .map(|copy| copy.place)
        .filter(|place| crate::archive::planner::usable(st, entry, *place))
        .find(|place| {
            st.state
                .presence
                .get(place)
                .and_then(|presence| presence.check_requested)
                .is_some_and(|requested| place_check_due(&entry.record, *place, requested))
        })
}

/// The request whose scan may run now: attached, not finished, none in flight, its pause over.
fn ready(presence: &Presence, now: TimeMs) -> Option<TimeMs> {
    let requested = presence.check_requested?;
    let scan = &presence.request_scan;
    let idle = scan.wish.is_none() && scan.idle_until.has_come(now);
    (presence.attached && !presence.request_scanned && idle).then_some(requested)
}

/// Asks the index for the next objects of one request, when the person's queue has room.
pub fn scan(st: &mut Stepper<'_>) {
    let free = st.state.queues.person.free();
    if free == 0 || !st.state.is_running() {
        return;
    }
    let now = st.now();
    let found =
        st.state.presence.iter().find_map(|(place, presence)| {
            ready(presence, now).map(|requested| (*place, requested))
        });
    let Some((place, requested)) = found else {
        return;
    };
    let batch = st.settings.values().scan_batch_max;
    let limit = u32::try_from(batch.min(u64::try_from(free).unwrap_or(0))).unwrap_or(1);
    let order = ScanOrder::Place { place, requested };
    let after = st
        .state
        .presence
        .get(&place)
        .and_then(|presence| presence.request_scan.cursor);
    let kind = WishKind::Scan {
        order,
        after,
        limit,
        as_of: now,
        at_places: vec![place],
    };
    let wish = st.wish(kind, Owner::Scan(order), Expect::Scan);
    st.state
        .presence
        .entry(place)
        .or_default()
        .request_scan
        .wish = Some(wish);
}

/// The moments the requests' scans may run next, for the step's next deadline.
pub fn scans_due(st: &Stepper<'_>) -> Vec<TimeMs> {
    if st.state.queues.person.free() == 0 || !st.state.is_running() {
        return Vec::new();
    }
    st.state
        .presence
        .values()
        .filter(|presence| presence.attached && presence.check_requested.is_some())
        .filter(|presence| !presence.request_scanned && presence.request_scan.wish.is_none())
        .map(|presence| presence.request_scan.idle_until)
        .collect()
}

/// A request's scan was answered: its objects become a person's requests (or, already in the
/// window, are decided again), and the cursor moves past the last one taken.
pub fn on_scanned(
    st: &mut Stepper<'_>,
    (place, requested): (PlaceId, TimeMs),
    answer: &WishAnswer,
) {
    let pause_end = st
        .now()
        .after(DurationMs(st.settings.values().scan_idle_ms));
    let presence = st.state.presence.entry(place).or_default();
    presence.request_scan.wish = None;
    if presence.check_requested != Some(requested) {
        // Asked again meanwhile: that request starts its own scan from the beginning.
        return;
    }
    let WishAnswer::Scanned { objects, end } = answer else {
        presence.request_scan.idle_until = pause_end;
        return;
    };
    let taken = take(st, objects);
    let presence = st.state.presence.entry(place).or_default();
    let all = taken == objects.len();
    if let Some(last) = taken.checked_sub(1).and_then(|index| objects.get(index)) {
        presence.request_scan.cursor = Some(*last);
    }
    presence.request_scanned = *end && all;
}

/// Takes objects in order as a person's requests until the queue is full; the number taken.
fn take(st: &mut Stepper<'_>, objects: &[ObjectId]) -> usize {
    let (now, turn) = (st.now(), st.state.scheduler.turn());
    let mut taken: usize = 0;
    for object in objects {
        if !take_one(st, *object, now, turn) {
            break;
        }
        taken = taken.saturating_add(1);
    }
    taken
}

/// Takes one object: reopens it when it is in the window, queues it otherwise; false when the
/// queue is full.
fn take_one(st: &mut Stepper<'_>, object: ObjectId, now: TimeMs, turn: u64) -> bool {
    if let Some(entry) = st.state.window.get_mut(object) {
        if entry.action == Action::Idle && entry.incoming.is_none() {
            entry.finished = false;
        }
        return true;
    }
    let person = &mut st.state.queues.person;
    if person.iter().any(|slot| slot.object == object) {
        return true;
    }
    let slot = Slot {
        object,
        since: now,
        turn,
    };
    person.push(slot).is_ok()
}
