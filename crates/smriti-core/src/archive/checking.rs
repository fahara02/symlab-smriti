//! Checks: a copy read from the medium and hashed. The outcome is journaled with the moment the
//! check began, so a later fact wins only if it began later. A place that does not answer gives
//! no outcome: away is never missing (guarantee 1).

use crate::archive::removal;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::base::units::TimeMs;
use crate::model::answer::WishAnswer;
use crate::model::fact::{CheckOutcome, Fact};
use crate::model::wish::WishKind;
use crate::plan::job::{Action, CheckPurpose, Entry};

/// Starts a check of the copy at `place`.
pub fn start_check(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId, purpose: CheckPurpose) {
    let object = entry.record.object;
    let wish = st.wish(
        WishKind::Check { place, object },
        Owner::Object(object),
        Expect::Hash,
    );
    entry.action = Action::Check {
        wish,
        place,
        started: st.now(),
        purpose,
    };
}

/// A check was answered.
pub fn on_check(
    st: &mut Stepper<'_>,
    entry: &mut Entry,
    (place, started, purpose): (PlaceId, TimeMs, CheckPurpose),
    answer: &WishAnswer,
) {
    let object = entry.record.object;
    let outcome = match answer {
        WishAnswer::Hashed(found) if *found == object => Some(CheckOutcome::Intact),
        WishAnswer::Hashed(_) => Some(CheckOutcome::Damaged),
        WishAnswer::NotFound => Some(CheckOutcome::Missing),
        WishAnswer::Done
        | WishAnswer::Published
        | WishAnswer::AlreadyThere
        | WishAnswer::Mismatch
        | WishAnswer::Held { .. }
        | WishAnswer::Removed
        | WishAnswer::Scanned { .. }
        | WishAnswer::Fetched(_)
        | WishAnswer::Compared { .. }
        | WishAnswer::Failed(_) => None,
    };
    let Some(outcome) = outcome else {
        entry.failed_places.push(place);
        if purpose == CheckPurpose::Witness {
            entry.removal = None;
        }
        return;
    };
    crate::archive::requests::copy_checked(st, object, place);
    let fact = Fact::Checked {
        object,
        place,
        outcome,
        at: started,
    };
    st.fact_for(entry, fact);
    if outcome == CheckOutcome::Damaged {
        entry.damage_seen.push(place);
    }
    if purpose == CheckPurpose::Witness {
        removal::witness_checked(entry, place, outcome == CheckOutcome::Intact);
    }
}

/// Starts moving the damaged copy at `place` aside.
pub fn start_set_aside(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId) {
    let object = entry.record.object;
    let kind = WishKind::SetAside { place, object };
    let wish = st.wish(kind, Owner::Object(object), Expect::Done);
    entry.action = Action::SetAside { wish, place };
}

/// A setting aside was answered.
pub fn on_set_aside(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId, answer: &WishAnswer) {
    if *answer == WishAnswer::Done {
        if entry.incoming.is_some() {
            return;
        }
        let object = entry.record.object;
        st.fact_for(entry, Fact::SetAside { object, place });
    } else {
        entry.failed_places.push(place);
    }
}
