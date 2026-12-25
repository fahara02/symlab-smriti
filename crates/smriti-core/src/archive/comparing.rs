//! Comparison with another engine: one at a time, page by page. A page names at most
//! `COMPARE_PAGE_MAX` objects the other engine holds and this one does not know; each is pulled,
//! and the next page is asked only when every pull of this one is answered. A pulled object
//! comes back as an offer and takes the usual path, so a known object is never written again.
//! Nothing of a comparison is journaled: after a restart it is asked again.

use crate::archive::commands::running_or_refuse;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::ObjectId;
use crate::base::units::WishId;
use crate::model::answer::WishAnswer;
use crate::model::compare::{
    COMPARE_DEADLINE, COMPARE_PAGE_MAX, CompareTally, PULL_DEADLINE, PeerId,
};
use crate::model::event::EventKind;
use crate::model::outcome::{Answer, Refused};
use crate::model::wish::WishKind;

/// A comparison under way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompareRun {
    /// The other engine.
    pub peer: PeerId,
    /// The page in flight.
    pub wish: Option<WishId>,
    /// The last object of the pages taken.
    pub after: Option<ObjectId>,
    /// Pulls in flight.
    pub pulls: u32,
    /// Pulls answered `Done`.
    pub pulled: u64,
    /// True once the last page was taken.
    pub end: bool,
    /// The tally of the last page.
    pub tally: CompareTally,
}

/// `Command::Compare`: starts a comparison, unless one runs.
pub fn start(st: &mut Stepper<'_>, peer: PeerId) {
    if !running_or_refuse(st) {
        return;
    }
    if let Some(run) = st.state.compare {
        let answer = if run.peer == peer {
            Answer::AlreadyHad
        } else {
            Answer::Refused(Refused::Comparing)
        };
        st.answer(answer);
        return;
    }
    st.state.compare = Some(CompareRun {
        peer,
        wish: None,
        after: None,
        pulls: 0,
        pulled: 0,
        end: false,
        tally: CompareTally::default(),
    });
    ask_page(st);
}

/// Asks the next page of the comparison.
fn ask_page(st: &mut Stepper<'_>) {
    let Some(run) = st.state.compare else {
        return;
    };
    let kind = WishKind::Compare {
        peer: run.peer,
        after: run.after,
        limit: COMPARE_PAGE_MAX,
    };
    let deadline = st.now().after(COMPARE_DEADLINE);
    let owner = (Owner::Compare(run.peer), Expect::Compare);
    let wish = st.wish_until(kind, owner, deadline);
    if let Some(run) = st.state.compare.as_mut() {
        run.wish = Some(wish);
    }
}

/// The answer to a page: its objects are pulled, or the comparison ends.
pub fn on_compared(st: &mut Stepper<'_>, peer: PeerId, answer: &WishAnswer) {
    let Some(run) = st.state.compare.filter(|run| run.peer == peer) else {
        return;
    };
    let WishAnswer::Compared {
        missing_here,
        end,
        tally,
    } = answer
    else {
        finish(st, false);
        return;
    };
    if !page_fits(missing_here, run.after) {
        st.answer(Answer::Refused(Refused::Malformed(
            "a comparison page over its limit or out of order",
        )));
        finish(st, false);
        return;
    }
    for object in missing_here {
        pull(st, peer, *object);
    }
    if let Some(run) = st.state.compare.as_mut() {
        run.wish = None;
        run.after = missing_here.last().copied().or(run.after);
        run.end = *end;
        run.tally = *tally;
    }
    next_if_idle(st);
}

/// True when a page names at most the limit, each object once, in id order after `after`.
fn page_fits(objects: &[ObjectId], after: Option<ObjectId>) -> bool {
    let within = u32::try_from(objects.len()).is_ok_and(|count| count <= COMPARE_PAGE_MAX);
    let mut last = after;
    let ordered = objects.iter().all(|object| {
        let fits = last.is_none_or(|before| before < *object);
        last = Some(*object);
        fits
    });
    within && ordered
}

/// Wishes one pull.
fn pull(st: &mut Stepper<'_>, peer: PeerId, object: ObjectId) {
    let deadline = st.now().after(PULL_DEADLINE);
    let kind = WishKind::Pull { peer, object };
    let _wish = st.wish_until(kind, (Owner::Pull(peer), Expect::Done), deadline);
    if let Some(run) = st.state.compare.as_mut() {
        run.pulls = run.pulls.saturating_add(1);
    }
}

/// The answer to a pull. A failed pull is listed in the step's failures; the object is found
/// missing again by the next comparison.
pub fn on_pulled(st: &mut Stepper<'_>, peer: PeerId, answer: &WishAnswer) {
    let Some(run) = st.state.compare.as_mut().filter(|run| run.peer == peer) else {
        return;
    };
    run.pulls = run.pulls.saturating_sub(1);
    if *answer == WishAnswer::Done {
        run.pulled = run.pulled.saturating_add(1);
    }
    next_if_idle(st);
}

/// When no pull is in flight: the next page, or the end.
fn next_if_idle(st: &mut Stepper<'_>) {
    let Some(run) = st.state.compare else {
        return;
    };
    if run.pulls > 0 || run.wish.is_some() {
        return;
    }
    if run.end {
        finish(st, true);
    } else {
        ask_page(st);
    }
}

/// Ends the comparison with its event.
fn finish(st: &mut Stepper<'_>, complete: bool) {
    let Some(run) = st.state.compare.take() else {
        return;
    };
    st.emit(EventKind::Compared {
        peer: run.peer,
        tally: run.tally,
        pulled: run.pulled,
        complete,
    });
}
