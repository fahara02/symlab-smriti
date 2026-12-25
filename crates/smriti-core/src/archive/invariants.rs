//! Checks after every step, of rules the core's own code must keep. A broken one is an internal
//! fault: the step gives out nothing (guarantee 14). Checks are put where state changes and
//! cost no more than the tables they read.

use crate::archive::journaling::is_work_fact;
use crate::archive::state::Owner;
use crate::archive::stepper::Stepper;
use crate::model::defaults::PENDING_RECORDS_MAX;
use crate::model::fact::Fact;

/// Runs every check.
pub fn check(st: &mut Stepper<'_>) {
    let window = &st.state.window;
    let within = window.len() <= window.capacity();
    st.ensure(within, "window-within-budget");
    let wishes_match = wishes_have_entries(st);
    st.ensure(wishes_match, "object-wishes-match-entries");
    let counted = facts_counted(st);
    st.ensure(counted, "work-facts-counted");
    let pending_bound = pending_within_bound(st);
    st.ensure(pending_bound, "journal-batch-within-budget");
}

/// Every wish for an object is its entry's action, and every entry's action has its wish.
fn wishes_have_entries(st: &Stepper<'_>) -> bool {
    let from_flights = st
        .state
        .flights
        .iter()
        .all(|(wish, flight)| match flight.owner {
            Owner::Object(object) => st
                .state
                .window
                .get(object)
                .is_some_and(|entry| entry.action.wish() == Some(*wish)),
            Owner::Append(_)
            | Owner::Ship(..)
            | Owner::Scan(_)
            | Owner::Read
            | Owner::Clean(_)
            | Owner::Compare(_)
            | Owner::Pull(_) => true,
        });
    let from_entries = st.state.window.entries().all(|(_, entry)| {
        entry
            .action
            .wish()
            .is_none_or(|wish| st.state.flights.contains_key(&wish))
    });
    from_flights && from_entries
}

/// The facts of work not yet committed are exactly those the window's entries count.
fn facts_counted(st: &Stepper<'_>) -> bool {
    let in_flight: &[Fact] = st
        .state
        .chain
        .flight()
        .map_or(&[], |flight| flight.facts.as_slice());
    let uncommitted = in_flight
        .iter()
        .chain(st.state.chain.pending())
        .filter(|fact| is_work_fact(fact))
        .count();
    let counted = st
        .state
        .window
        .entries()
        .map(|(_, entry)| entry.pending_facts)
        .fold(0_u64, u64::saturating_add);
    u64::try_from(uncommitted).is_ok_and(|uncommitted| uncommitted == counted)
}

/// The batch stays within its budget plus what the window's objects may add in one step each.
fn pending_within_bound(st: &Stepper<'_>) -> bool {
    let values = st.settings.values();
    let budget = values
        .journal_batch_facts_max
        .saturating_mul(PENDING_RECORDS_MAX);
    let per_object: u64 = 4;
    let window = u64::try_from(st.state.window.capacity()).unwrap_or(u64::MAX);
    st.state.chain.pending_count() <= budget.saturating_add(window.saturating_mul(per_object))
}
