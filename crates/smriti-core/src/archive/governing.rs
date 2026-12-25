//! The door for governance facts: placement policy, holds, retention, removal authorizations
//! and certificates. The engine decides them against the whole index (holds, approvers,
//! reachability, the policy's floor); the core checks their limits, journals them, and lets an
//! object in the window learn them at once, so a named hold stops a removal under way.

use crate::archive::commands::can_record;
use crate::archive::stepper::Stepper;
use crate::model::fact::Fact;
use crate::model::governance::fact::GovernanceFact;
use crate::model::outcome::{Answer, Refused};

/// Journals one governance fact, or refuses it with nothing changed.
pub fn record(st: &mut Stepper<'_>, fact: &GovernanceFact) {
    if !can_record(st) {
        return;
    }
    if let Err(what) = fact.check() {
        st.answer(Answer::Refused(Refused::Malformed(what)));
        return;
    }
    st.fact(Fact::Governance(Box::new(fact.clone())));
}
