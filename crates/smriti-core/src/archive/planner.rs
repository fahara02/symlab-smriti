//! The work on each object in the window. One action at a time, decided in a fixed order: move
//! damaged copies aside, check copies that fall due, repair by the plain rule, then an approved
//! removal with its proof. An object leaves when nothing is left and its facts are committed.
//! The loss-risk number is read nowhere here.

use crate::archive::checking;
use crate::archive::intake;
use crate::archive::removal::{self, Progress};
use crate::archive::requests;
use crate::archive::stepper::Stepper;
use crate::archive::writing;
use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{DurationMs, WishId};
use crate::ledger::count::{repair_target, valid_count};
use crate::ledger::rank::check_due;
use crate::model::answer::WishAnswer;
use crate::model::event::EventKind;
use crate::model::object::CopyState;
use crate::model::outcome::Failure;
use crate::model::wish::Source;
use crate::plan::job::{Action, CheckPurpose, Entry};

/// An answer for the work on `object`.
pub fn on_answer(st: &mut Stepper<'_>, object: ObjectId, wish: WishId, answer: &WishAnswer) {
    let Some(mut entry) = st.state.window.remove(object) else {
        st.ensure(false, "object-wish-has-its-entry");
        return;
    };
    st.ensure(
        entry.action.wish() == Some(wish),
        "object-wish-is-its-action",
    );
    let action = entry.action;
    entry.action = Action::Idle;
    match action {
        Action::Loading { .. } => intake::on_fetched(st, &mut entry, answer),
        Action::Write { job, .. } => writing::on_answer(st, &mut entry, job, answer),
        Action::Check {
            place,
            started,
            purpose,
            ..
        } => checking::on_check(st, &mut entry, (place, started, purpose), answer),
        Action::SetAside { place, .. } => checking::on_set_aside(st, &mut entry, place, answer),
        Action::Hold { place, sent, .. } => removal::on_hold(st, &mut entry, (place, sent), answer),
        Action::Remove {
            place, not_after, ..
        } => removal::on_remove(st, &mut entry, (place, not_after), answer),
        Action::Idle => {}
    }
    st.state.window.insert(object, entry);
}

/// Decides the next action of every idle object, and lets finished ones go.
pub fn drive(st: &mut Stepper<'_>) {
    let objects: Vec<ObjectId> = st.state.window.objects().collect();
    for object in objects {
        let Some(mut entry) = st.state.window.remove(object) else {
            continue;
        };
        if entry.action == Action::Idle && !entry.finished {
            decide(st, &mut entry);
        }
        let leaves = entry.finished && entry.action == Action::Idle && entry.pending_facts == 0;
        if leaves {
            crate::archive::requests::object_left(st, object);
        } else {
            st.state.window.insert(object, entry);
        }
    }
}

/// Decides one idle object's next action, or that it is finished.
fn decide(st: &mut Stepper<'_>, entry: &mut Entry) {
    if !st.journal_has_room() {
        return;
    }
    if entry.incoming.is_some() {
        first_copy(st, entry);
        return;
    }
    if let Some(place) = damaged_copy(st, entry) {
        set_aside_or_check(st, entry, place);
    } else if let Some(place) = copy_due(st, entry).or_else(|| requests::requested_check(st, entry))
    {
        checking::start_check(st, entry, place, CheckPurpose::Routine);
    } else if let Some((target, source)) = repair(st, entry) {
        writing::start(st, entry, target, Source::Place(source));
    } else if let Some(place) = missing_to_recheck(st, entry) {
        entry.rechecked.push(place);
        checking::start_check(st, entry, place, CheckPurpose::Routine);
    } else if removal::wanted(entry) {
        remove(st, entry);
    } else {
        entry.finished = true;
    }
}

/// Takes the next step of an approved removal; a removal that cannot run ends this stay.
fn remove(st: &mut Stepper<'_>, entry: &mut Entry) {
    match removal::advance(st, entry) {
        Progress::Acted | Progress::Wait => {}
        Progress::Blocked(reason) => {
            let object = entry.record.object;
            st.failure(Failure::RemovalWaiting { object, reason });
            entry.removal = None;
            entry.finished = true;
        }
    }
}

/// Moves a damaged copy aside when this stay saw the damage itself, or checks it first.
fn set_aside_or_check(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId) {
    if entry.damage_seen.contains(&place) {
        checking::start_set_aside(st, entry, place);
    } else {
        checking::start_check(st, entry, place, CheckPurpose::Routine);
    }
}

/// True when the archive may send work for this object to `place` in this stay.
pub fn usable(st: &Stepper<'_>, entry: &Entry, place: PlaceId) -> bool {
    st.state.is_attached(place) && !entry.failed_places.contains(&place)
}

/// Starts the first copy of an offered object at the first place that counts, or gives up.
fn first_copy(st: &mut Stepper<'_>, entry: &mut Entry) {
    let level = st.settings.values().count_level;
    let now = st.now();
    let target = repair_target(&entry.record, &st.state.places, (level, now), &|place| {
        usable(st, entry, place)
    });
    match target {
        Some(place) => writing::start(st, entry, place, Source::Incoming),
        None => {
            let object = entry.record.object;
            entry.incoming = None;
            entry.finished = true;
            st.emit(EventKind::NotAccepted { object });
        }
    }
}

/// A damaged copy at a usable place, to move aside once this stay saw the damage itself.
fn damaged_copy(st: &Stepper<'_>, entry: &Entry) -> Option<PlaceId> {
    entry
        .record
        .copies
        .iter()
        .filter(|copy| matches!(copy.state, CopyState::Damaged { .. }))
        .map(|copy| copy.place)
        .find(|place| usable(st, entry, *place))
}

/// A copy at a usable place whose check falls due.
fn copy_due(st: &Stepper<'_>, entry: &Entry) -> Option<PlaceId> {
    let lead = DurationMs(st.settings.values().check_lead_ms);
    let mut record = entry.record.clone();
    record.copies.retain(|copy| usable(st, entry, copy.place));
    check_due(&record, &st.state.places, st.now(), lead)
}

/// A place to look at again, once per stay, when the object is below its target and has no
/// verified copy to repair from: a missing or set-aside copy, or a place with no record. A file
/// that came back (an old disk) or whose facts were lost in a crash is found only by a check.
fn missing_to_recheck(st: &Stepper<'_>, entry: &Entry) -> Option<PlaceId> {
    let values = st.settings.values();
    let (level, now) = (values.count_level, st.now());
    let below = valid_count(&entry.record, &st.state.places, level, now) < values.copies_target;
    let copies = &entry.record.copies;
    let has_source = copies.iter().any(|copy| {
        matches!(copy.state, CopyState::Verified { .. }) && usable(st, entry, copy.place)
    });
    if !below || has_source {
        return None;
    }
    st.state
        .places
        .places()
        .map(|place| place.place)
        .filter(|place| {
            matches!(
                entry.record.copy_at(*place),
                None | Some(CopyState::Missing { .. } | CopyState::SetAside)
            )
        })
        .find(|place| usable(st, entry, *place) && !entry.rechecked.contains(place))
}

/// The place to write a new copy to and the place to copy it from, when the object is below
/// its target and a place would raise its count.
fn repair(st: &Stepper<'_>, entry: &Entry) -> Option<(PlaceId, PlaceId)> {
    let values = st.settings.values();
    let (level, now) = (values.count_level, st.now());
    if valid_count(&entry.record, &st.state.places, level, now) >= values.copies_target {
        return None;
    }
    let target = repair_target(&entry.record, &st.state.places, (level, now), &|place| {
        usable(st, entry, place)
    })?;
    let source = entry
        .record
        .copies
        .iter()
        .filter(|copy| matches!(copy.state, CopyState::Verified { .. }))
        .map(|copy| copy.place)
        .find(|place| *place != target && usable(st, entry, *place))?;
    Some((target, source))
}
