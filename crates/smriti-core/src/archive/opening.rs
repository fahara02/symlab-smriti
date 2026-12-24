//! Opening: the journals of every place are merged in rounds, then the archive runs. A stop
//! waits for a person, who lets the archive go on under a new writer; the records the stop held
//! stay on disk untouched.

use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::journal::merge::RoundOutcome;
use crate::model::command::MergeInput;
use crate::model::event::EventKind;
use crate::model::outcome::{Answer, Refused};

/// Takes one round of the merge, or its end.
pub fn merge(st: &mut Stepper<'_>, input: &MergeInput) {
    if !st.state.reading {
        st.answer(Answer::Refused(Refused::NotReading));
        return;
    }
    match input {
        MergeInput::Round {
            number,
            writer,
            candidates,
        } => {
            let places_max = usize::try_from(st.settings.values().places_max).unwrap_or(0);
            if !st.state.merge.in_order(*number, *writer) || candidates.len() > places_max {
                st.answer(Answer::Refused(Refused::Malformed(
                    "round out of order or too wide",
                )));
                return;
            }
            round(st, (*number, *writer), candidates);
        }
        MergeInput::End => {
            st.state.reading = false;
            if st.state.stop.is_none() {
                opened(st);
            }
        }
    }
}

/// Takes one round; after a stop, rounds are held and only move the clock past them.
fn round(
    st: &mut Stepper<'_>,
    (number, writer): (crate::base::units::RecordNo, PlaceId),
    candidates: &[crate::model::command::Candidate],
) {
    if st.state.stop.is_some() {
        st.state.merge.hold(number, writer);
        st.state.chain.observe_number(number);
        return;
    }
    let (outcome, failures) = st
        .state
        .merge
        .round((number, writer), candidates, st.hasher);
    for failure in failures {
        st.failure(failure);
    }
    match outcome {
        RoundOutcome::Taken(sealed) => {
            for fact in &sealed.record.facts {
                st.state.places.apply(fact);
            }
            st.state.chain.observe(&sealed);
            st.emit(EventKind::Replayed {
                number,
                writer,
                hash: sealed.hash,
                facts: sealed.record.facts,
            });
        }
        RoundOutcome::Skipped => {}
        RoundOutcome::Stop(stop) => {
            st.state.stop = Some(stop);
            st.state.chain.observe_number(number);
            st.emit(EventKind::Stopped(stop));
        }
    }
}

/// The archive runs: every declared place is known, none attached yet.
fn opened(st: &mut Stepper<'_>) {
    let places: Vec<PlaceId> = st.state.places.places().map(|place| place.place).collect();
    for place in places {
        let _known = st.state.presence.entry(place).or_default();
    }
    let (epoch, writer) = (st.state.epoch, st.state.chain.writer());
    st.emit(EventKind::Opened { epoch, writer });
}

/// A person lets a stopped archive go on under `writer`.
pub fn resume(st: &mut Stepper<'_>, writer: PlaceId) {
    if st.state.stop.is_none() {
        st.answer(Answer::Refused(Refused::NotStopped));
        return;
    }
    if st.state.reading {
        st.answer(Answer::Refused(Refused::NotOpen));
        return;
    }
    if writer == PlaceId::default() || writer == st.state.chain.writer() {
        st.answer(Answer::Refused(Refused::Malformed(
            "resume needs a new writer id",
        )));
        return;
    }
    st.state.chain.resume(writer);
    st.state.stop = None;
    st.emit(EventKind::Resumed { writer });
    opened(st);
}
