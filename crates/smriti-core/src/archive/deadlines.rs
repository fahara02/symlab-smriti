//! Deadlines: every wish is given up at its deadline, and the step says when the next thing
//! falls due, so nothing waits for ever (guarantee 12).

use crate::archive::answers;
use crate::archive::state::ScanState;
use crate::archive::stepper::Stepper;
use crate::base::units::{TimeMs, WishId};
use crate::model::answer::{WishAnswer, WishFailure};
use crate::model::outcome::Failure;

/// Gives up every wish whose deadline has come: it is forgotten, and whoever waited learns it
/// failed as unreachable.
pub fn expire(st: &mut Stepper<'_>) {
    let now = st.now();
    let due: Vec<(WishId, crate::archive::state::InFlight)> = st
        .state
        .flights
        .iter()
        .filter(|(_, flight)| flight.deadline.has_come(now))
        .map(|(wish, flight)| (*wish, *flight))
        .collect();
    for (wish, flight) in due {
        st.failure(Failure::TimedOut { wish });
        st.forget(wish);
        let answer = WishAnswer::Failed(WishFailure::Unreachable);
        answers::deliver(st, wish, flight.owner, &answer);
    }
}

/// The next moment something falls due by itself: a wish's deadline, or a scan's pause end.
#[must_use]
pub fn next(st: &Stepper<'_>) -> Option<TimeMs> {
    let flights = st.state.flights.values().map(|flight| flight.deadline);
    let scans = if st.state.is_running() {
        let repair_room = st.state.queues.repair.free() > 0;
        let check_room = st.state.queues.check.free() > 0;
        [
            scan_due(&st.state.repair_scan, repair_room),
            scan_due(&st.state.check_scan, check_room),
        ]
    } else {
        [None, None]
    };
    // A journal record waiting out its back-off after a failed append falls due by itself.
    let append_retry = st
        .state
        .chain
        .flight()
        .filter(|flight| flight.sent.is_empty() && flight.failed > 0)
        .map(|flight| flight.retry_after);
    flights
        .chain(scans.into_iter().flatten())
        .chain(append_retry)
        .chain(ship_retries(st))
        .chain(crate::archive::requests::scans_due(st))
        .min()
}

/// When lagging attached places may be shipped records again after a failure.
fn ship_retries(st: &Stepper<'_>) -> Vec<TimeMs> {
    let Some(head) = st.state.chain.head().filter(|_| st.state.is_running()) else {
        return Vec::new();
    };
    st.state
        .presence
        .values()
        .filter(|presence| presence.attached && presence.ship.is_none())
        .filter(|presence| presence.journal_through < head.number)
        .map(|presence| presence.ship_after)
        .collect()
}

/// When a scan with room and none in flight may run next.
fn scan_due(scan: &ScanState, has_room: bool) -> Option<TimeMs> {
    (scan.wish.is_none() && has_room).then_some(scan.idle_until)
}
