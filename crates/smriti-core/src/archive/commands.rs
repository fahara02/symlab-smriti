//! The door: every command is checked here and sent on. A refused command changes nothing.

use crate::archive::answers;
use crate::archive::comparing;
use crate::archive::governing;
use crate::archive::opening;
use crate::archive::presence;
use crate::archive::requests;
use crate::archive::stepper::Stepper;
use crate::model::command::{Command, Decision, Incoming};
use crate::model::correction::Correction;
use crate::model::fact::{Fact, foreign_fits};
use crate::model::label::{LabelChange, check_change};
use crate::model::outcome::{Answer, Refused, WorkClass};
use crate::plan::queue::{IncomingSlot, Slot};

/// Sends one command on.
pub fn dispatch(st: &mut Stepper<'_>, command: &Command) {
    match command {
        Command::Accept(incoming) => accept(st, incoming),
        Command::Answer { wish, answer } => answers::route(st, *wish, answer),
        Command::Decide(decision) => decide(st, *decision),
        Command::Place(change) => presence::change(st, *change),
        Command::DeclareDomain(node) => presence::declare_domain(st, node),
        Command::DeclarePlace(place) => presence::declare_place(st, place),
        Command::DescribePlace(attributes) => presence::describe_place(st, attributes),
        Command::GroupDevices(group) => presence::group_devices(st, group),
        Command::Label(change) => label(st, change),
        Command::Merge(input) => opening::merge(st, input),
        Command::Correct(correction) => correct(st, correction, false),
        Command::RevokeCorrection(correction) => correct(st, correction, true),
        Command::Tick => {}
        Command::Compare { peer } => comparing::start(st, *peer),
        Command::Govern(fact) => governing::record(st, fact),
        Command::CheckPlace(place) => requests::check_place(st, *place),
        Command::CheckCopy { object, place } => requests::check_copy(st, *object, *place),
    }
}

/// True when the archive runs; otherwise the command is refused and false.
pub fn running_or_refuse(st: &mut Stepper<'_>) -> bool {
    if st.state.reading {
        st.answer(Answer::Refused(Refused::NotOpen));
        return false;
    }
    if st.state.stop.is_some() {
        st.answer(Answer::Refused(Refused::Stopped));
        return false;
    }
    true
}

/// True when the archive runs and the journal has room for a fact.
pub fn can_record(st: &mut Stepper<'_>) -> bool {
    if !running_or_refuse(st) {
        return false;
    }
    if !st.journal_has_room() {
        st.answer(Answer::Refused(Refused::JournalBusy));
        return false;
    }
    true
}

/// Queues an offered object, once.
fn accept(st: &mut Stepper<'_>, incoming: &Incoming) {
    if !running_or_refuse(st) {
        return;
    }
    if !foreign_fits(&incoming.foreign) {
        st.answer(Answer::Refused(Refused::Malformed(
            "foreign digests over their limits",
        )));
        return;
    }
    let object = incoming.object;
    let queued = st
        .state
        .queues
        .incoming
        .iter()
        .any(|slot| slot.incoming.object == object);
    if queued || st.state.window.contains(object) {
        st.answer(Answer::AlreadyHad);
        return;
    }
    let slot = IncomingSlot {
        incoming: incoming.clone(),
        since: st.now(),
        turn: st.state.scheduler.turn(),
    };
    if st.state.queues.incoming.push(slot).is_err() {
        st.answer(Answer::Refused(Refused::QueueFull(WorkClass::New)));
    }
}

/// Records a change of an object's labels that keeps its limits. Whether the object will hold
/// too many labels after it is for the fold to judge: the core does not see the labels.
fn label(st: &mut Stepper<'_>, change: &LabelChange) {
    if !can_record(st) {
        return;
    }
    match check_change(&change.set, &change.unset) {
        Ok(()) => st.fact(Fact::Labelled(change.clone())),
        Err(problem) => st.answer(Answer::Refused(Refused::Label(problem))),
    }
}

/// Records a person's decision.
fn decide(st: &mut Stepper<'_>, decision: Decision) {
    if let Decision::Resume { writer } = decision {
        opening::resume(st, writer);
        return;
    }
    if !can_record(st) {
        return;
    }
    let fact = match decision {
        Decision::ApproveRemoval { object, place } => {
            if !approve(st, object, place) {
                return;
            }
            Fact::RemovalApproved { object, place }
        }
        Decision::Hold { object } => Fact::Held { object },
        Decision::Release { object } => Fact::Released { object },
        Decision::Link {
            object,
            derived_from,
        } => Fact::Linked {
            object,
            derived_from,
        },
        Decision::Withdraw { object } => Fact::Withdrawn { object },
        Decision::Resume { .. } => return,
    };
    st.fact(fact);
}

/// Records a person's correction, once it fits its own limits. The retired object is only
/// hidden: no wish follows from it.
fn correct(st: &mut Stepper<'_>, correction: &Correction, revoke: bool) {
    if !can_record(st) {
        return;
    }
    if let Err(problem) = correction.check() {
        st.answer(Answer::Refused(Refused::Correction(problem)));
        return;
    }
    let fact = if revoke {
        Fact::CorrectionRevoked(correction.clone())
    } else {
        Fact::Corrected(correction.clone())
    };
    st.fact(fact);
}

/// Checks an approval and queues its object for a person's request; false when refused.
fn approve(
    st: &mut Stepper<'_>,
    object: crate::base::ids::ObjectId,
    place: crate::base::ids::PlaceId,
) -> bool {
    let Some(declared) = st.state.places.place(place) else {
        st.answer(Answer::Refused(Refused::UnknownPlace));
        return false;
    };
    if declared.offline_only {
        st.answer(Answer::Refused(Refused::OfflineOnly));
        return false;
    }
    if st
        .state
        .queues
        .person
        .iter()
        .any(|slot| slot.object == object)
    {
        return true;
    }
    let slot = Slot {
        object,
        since: st.now(),
        turn: st.state.scheduler.turn(),
    };
    if st.state.queues.person.push(slot).is_err() {
        st.answer(Answer::Refused(Refused::QueueFull(WorkClass::Person)));
        return false;
    }
    true
}
