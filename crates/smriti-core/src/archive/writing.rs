//! The safe-write recipe as a run of wishes (guarantee 2): bytes into a new temporary file,
//! flush it, give it its final name without replacing anything, flush the folder, read it back
//! and hash it; then the facts go to the journal, and the receipt comes only at the commit. A
//! failed flush makes the content unknown: it is written again from its source, never retried
//! and trusted (guarantee 9). An existing name with other bytes is never replaced, and is checked
//! before anything is decided about it (guarantee 3).

use crate::archive::checking;
use crate::archive::planner::usable;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::model::answer::{WishAnswer, WishFailure};
use crate::model::fact::{CheckOutcome, Fact};
use crate::model::outcome::Failure;
use crate::model::wish::{Source, WishKind};
use crate::plan::job::{Action, CheckPurpose, Entry, WriteJob, WriteStage};

/// Starts a write of the object at `place` from `source`.
pub fn start(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId, source: Source) {
    entry.attempts = entry.attempts.saturating_add(1);
    let object = entry.record.object;
    let kind = WishKind::WriteTemp {
        place,
        object,
        source,
    };
    let wish = st.wish(kind, Owner::Object(object), Expect::Done);
    let job = WriteJob {
        place,
        source,
        stage: WriteStage::Temp,
        temp: wish,
        read_at: st.now(),
    };
    entry.action = Action::Write { wish, job };
}

/// What an answer to one step of the recipe leads to.
enum Next {
    /// The next step's wish.
    Wish(WriteStage, WishKind, Expect),
    /// The step failed.
    Failed(WishFailure),
    /// The copy is stored.
    Stored,
    /// The copy is wrong.
    Bad(CheckOutcome),
    /// A file of that name with other bytes is there: which of the two is wrong is not known.
    Mismatch,
    /// An answer that fits no step: the place is given up.
    GiveUp,
}

/// One step of the recipe was answered.
pub fn on_answer(st: &mut Stepper<'_>, entry: &mut Entry, job: WriteJob, answer: &WishAnswer) {
    let object = entry.record.object;
    match next_step(job, object, answer) {
        Next::Wish(stage, kind, expect) => {
            let wish = st.wish(kind, Owner::Object(object), expect);
            let read_at = st.now();
            let job = WriteJob {
                stage,
                read_at,
                ..job
            };
            entry.action = Action::Write { wish, job };
        }
        Next::Failed(failure) => failed(st, entry, job, failure),
        Next::Stored => stored(st, entry, job),
        Next::Bad(outcome) => bad_copy(st, entry, job, outcome),
        Next::Mismatch => mismatch(st, entry, job),
        Next::GiveUp => give_up(st, entry, job.place),
    }
}

/// The step that follows an answer.
fn next_step(job: WriteJob, object: crate::base::ids::ObjectId, answer: &WishAnswer) -> Next {
    let (place, temp) = (job.place, job.temp);
    match (job.stage, answer) {
        (_, WishAnswer::Failed(failure)) => Next::Failed(*failure),
        (WriteStage::Temp, WishAnswer::Done) => Next::Wish(
            WriteStage::SyncFile,
            WishKind::SyncFile { place, temp },
            Expect::Done,
        ),
        (WriteStage::SyncFile, WishAnswer::Done) => {
            let kind = WishKind::Publish {
                place,
                temp,
                object,
            };
            Next::Wish(WriteStage::Publish, kind, Expect::Publish)
        }
        (WriteStage::Publish, WishAnswer::Published | WishAnswer::AlreadyThere) => {
            let kind = WishKind::SyncFolder { place, object };
            Next::Wish(WriteStage::SyncFolder, kind, Expect::Done)
        }
        (WriteStage::Publish, WishAnswer::Mismatch) => Next::Mismatch,
        (WriteStage::SyncFolder, WishAnswer::Done) => Next::Wish(
            WriteStage::ReadBack,
            WishKind::ReadBack { place, object },
            Expect::Hash,
        ),
        (WriteStage::ReadBack, WishAnswer::Hashed(found)) if *found == object => Next::Stored,
        (WriteStage::ReadBack, WishAnswer::Hashed(_)) => Next::Bad(CheckOutcome::Damaged),
        (WriteStage::ReadBack, WishAnswer::NotFound) => Next::Bad(CheckOutcome::Missing),
        (_, _) => Next::GiveUp,
    }
}

/// A step failed: after a failed flush the write starts again from its source, a few times;
/// any other failure gives the place up for this stay.
fn failed(st: &mut Stepper<'_>, entry: &mut Entry, job: WriteJob, failure: WishFailure) {
    let again = failure == WishFailure::FlushFailed
        && entry.attempts < st.settings.values().write_attempts_max
        && usable(st, entry, job.place);
    if again {
        start(st, entry, job.place, job.source);
    } else {
        give_up(st, entry, job.place);
    }
}

/// The copy is written and read back whole: its facts go to the journal.
fn stored(st: &mut Stepper<'_>, entry: &mut Entry, job: WriteJob) {
    let object = entry.record.object;
    if let Some(offer) = entry.incoming.take() {
        let fact = Fact::Accepted {
            object,
            size: offer.size,
            derived_from: offer.derived_from,
            foreign: offer.foreign,
        };
        st.fact_for(entry, fact);
        entry.accepting = true;
    }
    let fact = Fact::Stored {
        object,
        place: job.place,
        at: job.read_at,
    };
    st.fact_for(entry, fact);
    entry.attempts = 0;
}

/// The copy read back wrong, or its name held other bytes. For an accepted object the copy's
/// state is journaled, and the planner moves it aside and writes again; an offered object
/// records nothing before it is accepted and tries another place.
fn bad_copy(st: &mut Stepper<'_>, entry: &mut Entry, job: WriteJob, outcome: CheckOutcome) {
    if entry.incoming.is_some() {
        return give_up(st, entry, job.place);
    }
    let fact = Fact::Checked {
        object: entry.record.object,
        place: job.place,
        outcome,
        at: job.read_at,
    };
    st.fact_for(entry, fact);
    if outcome == CheckOutcome::Damaged {
        entry.damage_seen.push(job.place);
    }
    if entry.attempts >= st.settings.values().write_attempts_max {
        give_up(st, entry, job.place);
    }
}

/// A file of the object's name is there with other bytes than the temporary file. Either may be
/// the wrong one (a torn write mismatches a sound original too), so for an accepted object the
/// file there is checked, and only a check that finds it damaged lets it be moved aside. For an
/// offered object the index has no copy: the file is left over from an earlier attempt, and is
/// moved aside, kept, so the name can be written.
fn mismatch(st: &mut Stepper<'_>, entry: &mut Entry, job: WriteJob) {
    if entry.attempts >= st.settings.values().write_attempts_max {
        return give_up(st, entry, job.place);
    }
    if entry.incoming.is_some() {
        return checking::start_set_aside(st, entry, job.place);
    }
    checking::start_check(st, entry, job.place, CheckPurpose::Routine);
}

/// Gives the place up for this stay of the object.
fn give_up(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId) {
    let object = entry.record.object;
    st.failure(Failure::WriteGivenUp { object, place });
    entry.failed_places.push(place);
    entry.attempts = 0;
}
