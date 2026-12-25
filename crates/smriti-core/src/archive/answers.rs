//! Answers to wishes: checked against the wish they answer, then sent to whoever waits. An
//! answer to no wish in flight, or of the wrong kind, is refused and changes nothing.

use crate::archive::comparing;
use crate::archive::intake;
use crate::archive::journaling;
use crate::archive::planner;
use crate::archive::requests;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::units::WishId;
use crate::model::answer::WishAnswer;
use crate::model::outcome::{Answer, Failure, Refused};
use crate::model::wish::ScanOrder;

/// Checks an answer and sends it on.
pub fn route(st: &mut Stepper<'_>, wish: WishId, answer: &WishAnswer) {
    let Some(flight) = st.state.flights.get(&wish).copied() else {
        st.answer(Answer::Refused(Refused::UnknownWish));
        return;
    };
    if !fits(flight.expect, answer) {
        st.answer(Answer::Refused(Refused::WrongAnswer));
        return;
    }
    let _answered = st.state.flights.remove(&wish);
    if let WishAnswer::Failed(failure) = answer {
        st.failure(Failure::WishFailed {
            wish,
            failure: *failure,
        });
    }
    deliver(st, wish, flight.owner, answer);
}

/// Sends an answer, or a failure for a wish given up, to whoever waits.
pub fn deliver(st: &mut Stepper<'_>, wish: WishId, owner: Owner, answer: &WishAnswer) {
    match owner {
        Owner::Object(object) => planner::on_answer(st, object, wish, answer),
        Owner::Append(place) => journaling::on_append(st, place, wish, answer),
        Owner::Ship(place, through) => journaling::on_ship(st, place, through, answer),
        Owner::Scan(ScanOrder::Place { place, requested }) => {
            requests::on_scanned(st, (place, requested), answer);
        }
        Owner::Scan(order) => intake::on_scanned(st, order, answer),
        Owner::Compare(peer) => comparing::on_compared(st, peer, answer),
        Owner::Pull(peer) => comparing::on_pulled(st, peer, answer),
        Owner::Read | Owner::Clean(_) => {}
    }
}

/// True when `answer` is one the wish can have.
fn fits(expect: Expect, answer: &WishAnswer) -> bool {
    match answer {
        WishAnswer::Failed(_) => true,
        WishAnswer::Done => expect == Expect::Done,
        WishAnswer::Published | WishAnswer::AlreadyThere | WishAnswer::Mismatch => {
            expect == Expect::Publish
        }
        WishAnswer::Hashed(_) | WishAnswer::NotFound => expect == Expect::Hash,
        WishAnswer::Held { .. } => expect == Expect::Hold,
        WishAnswer::Removed => expect == Expect::Remove,
        WishAnswer::Scanned { .. } => expect == Expect::Scan,
        WishAnswer::Fetched(_) => expect == Expect::Fetch,
        WishAnswer::Compared { .. } => expect == Expect::Compare,
    }
}
