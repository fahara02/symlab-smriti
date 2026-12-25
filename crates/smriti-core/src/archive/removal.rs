//! Removal with proof (guarantee 5). A copy is removed only with a person's recorded approval,
//! and with witnesses: checked copies on distinct other devices, one at another site, by
//! default two. A witness place that can hold is asked to hold its copy for a duration it
//! measures on its own monotonic clock, and is checked after the hold began. The archive counts
//! a hold from the moment it asked, less a margin, on its own clock: a hold began no earlier,
//! so the removal's last moment lies inside every hold. A witness place that cannot hold is
//! checked in this removal and journaled as a witness before the removal is asked. A holder's
//! restart makes its holds unknown: the removal waits for fresh ones. The removal wish carries
//! its last moment and fails if it would run after it.

use crate::archive::checking;
use crate::archive::planner::usable;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::base::units::{DurationMs, TimeMs};
use crate::ledger::count::{RemovalRule, witnesses};
use crate::model::answer::WishAnswer;
use crate::model::event::EventKind;
use crate::model::fact::Fact;
use crate::model::object::CopyState;
use crate::model::outcome::Failure;
use crate::model::wish::WishKind;
use crate::plan::job::{Action, CheckPurpose, Entry, HoldGrant, RemovalJob, Witness};

/// The witnesses of a removal at the end of the object's retention: none, for every copy goes.
/// Such a removal was authorized only with its retention ended, no hold, the approvers the
/// policy asks for and every copy reachable (or a person's decision): the proof is the decision.
const DISPOSAL_RULE: RemovalRule = RemovalRule {
    devices_min: 0,
    other_sites_min: 0,
};

/// How a removal went on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// A wish was made.
    Acted,
    /// It waits for its facts to be committed.
    Wait,
    /// It cannot run in this stay; the text names the missing proof.
    Blocked(&'static str),
}

/// True when the object has an approved removal, no person's hold and no named hold.
#[must_use]
pub fn wanted(entry: &Entry) -> bool {
    !entry.record.held
        && entry.record.governance.holds.is_empty()
        && !entry.record.approvals.is_empty()
}

/// Takes the next step of the object's first approved removal.
pub fn advance(st: &mut Stepper<'_>, entry: &mut Entry) -> Progress {
    let Some(place) = entry.record.approvals.first().copied() else {
        return Progress::Blocked("no approval");
    };
    if let Err(reason) = may_remove(st, entry, place) {
        return Progress::Blocked(reason);
    }
    let rounds_max = st.settings.values().write_attempts_max;
    let job = match entry.removal.take() {
        Some(job) if job.place == place => job,
        Some(_) | None => match choose(st, entry, place) {
            Some(job) => job,
            None => return Progress::Blocked("too few checked copies on other devices"),
        },
    };
    if job.rounds > rounds_max {
        return Progress::Blocked("holds ran out too often");
    }
    entry.removal = Some(job);
    match next_witness_step(st, entry) {
        Some(progress) => progress,
        None => ask_removal(st, entry, place),
    }
}

/// Why the copy at `place` may not be removed now, if it may not.
fn may_remove(st: &Stepper<'_>, entry: &Entry, place: PlaceId) -> Result<(), &'static str> {
    let declared = st.state.places.place(place).ok_or("place not declared")?;
    if declared.offline_only {
        return Err("a place mostly away: removal only by a person");
    }
    if !usable(st, entry, place) {
        return Err("the place is away");
    }
    if matches!(entry.record.copy_at(place), None | Some(CopyState::Removed)) {
        return Err("no copy there");
    }
    if entry
        .record
        .witnesses
        .iter()
        .any(|(witness, _)| *witness == place)
    {
        return Err("the copy is a witness of another removal");
    }
    Ok(())
}

/// Chooses the witnesses of removing the copy at `place`.
fn choose(st: &Stepper<'_>, entry: &Entry, place: PlaceId) -> Option<RemovalJob> {
    let values = st.settings.values();
    let rule = if entry.record.governance.disposing() {
        DISPOSAL_RULE
    } else {
        RemovalRule {
            devices_min: values.removal_devices_min,
            other_sites_min: values.removal_other_sites_min,
        }
    };
    let usable_witness = |witness: PlaceId| usable(st, entry, witness);
    let chosen = witnesses(
        &entry.record,
        &st.state.places,
        place,
        (rule, &usable_witness),
    )?;
    let witnesses = chosen
        .into_iter()
        .map(|place| Witness {
            place,
            hold: None,
            checked: false,
        })
        .collect();
    Some(RemovalJob {
        place,
        witnesses,
        rounds: 0,
    })
}

/// The next wish a witness needs, if any: a hold, a fresh check, or its journal record.
fn next_witness_step(st: &mut Stepper<'_>, entry: &mut Entry) -> Option<Progress> {
    let job = entry.removal.clone()?;
    for witness in &job.witnesses {
        let can_hold = st
            .state
            .places
            .place(witness.place)
            .is_some_and(|place| place.can_hold);
        if !usable(st, entry, witness.place) {
            return Some(Progress::Blocked("a witness is away"));
        }
        if can_hold && !hold_in_force(st, witness.hold) {
            ask_hold(st, entry, witness.place);
            return Some(Progress::Acted);
        }
        if !witness.checked {
            checking::start_check(st, entry, witness.place, CheckPurpose::Witness);
            return Some(Progress::Acted);
        }
        let pair = (witness.place, job.place);
        if !can_hold && !entry.record.witnesses.contains(&pair) {
            let object = entry.record.object;
            let (witness, removal) = pair;
            let fact = Fact::Witnessed {
                object,
                witness,
                removal,
            };
            st.fact_for(entry, fact);
        }
    }
    None
}

/// True when the hold still covers the step's moment, by the archive's own reckoning.
fn hold_in_force(st: &Stepper<'_>, hold: Option<HoldGrant>) -> bool {
    hold.is_some_and(|hold| !hold_end(st, hold).has_come(st.now()))
}

/// The last moment a hold covers on the archive's clock: from when it was asked, less the
/// margin. A hold began after it was asked, so it lasts at least this long.
fn hold_end(st: &Stepper<'_>, hold: HoldGrant) -> TimeMs {
    let margin = DurationMs(st.settings.values().hold_margin_ms);
    hold.sent.after(hold.duration).before(margin)
}

/// Asks a witness to hold its copy.
fn ask_hold(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId) {
    let object = entry.record.object;
    let duration = DurationMs(st.settings.values().hold_ms);
    let kind = WishKind::Hold {
        place,
        object,
        duration,
    };
    let wish = st.wish(kind, Owner::Object(object), Expect::Hold);
    let sent = st.now();
    entry.action = Action::Hold { wish, place, sent };
    if let Some(job) = entry.removal.as_mut() {
        for witness in job
            .witnesses
            .iter_mut()
            .filter(|witness| witness.place == place)
        {
            if witness.hold.is_some() {
                job.rounds = job.rounds.saturating_add(1);
            }
            witness.hold = None;
            witness.checked = false;
        }
    }
}

/// Every witness is held, checked and journaled: the removal is asked, with its last moment.
fn ask_removal(st: &mut Stepper<'_>, entry: &mut Entry, place: PlaceId) -> Progress {
    if entry.pending_facts > 0 {
        return Progress::Wait;
    }
    let usual = st.now().after(st.settings.wish_deadline());
    let holds = entry.removal.iter().flat_map(|job| job.witnesses.iter());
    let not_after = holds
        .filter_map(|witness| witness.hold)
        .map(|hold| hold_end(st, hold))
        .min()
        .unwrap_or(usual);
    if not_after.has_come(st.now()) {
        return Progress::Wait;
    }
    let object = entry.record.object;
    let kind = WishKind::Remove {
        place,
        object,
        not_after,
    };
    let deadline = not_after.min(usual);
    let wish = st.wish_until(kind, (Owner::Object(object), Expect::Remove), deadline);
    entry.action = Action::Remove {
        wish,
        place,
        not_after,
    };
    Progress::Acted
}

/// A hold was answered. A boot number other than the place's present one is a hold of a
/// holder that has restarted since: unknown, not taken.
pub fn on_hold(
    st: &mut Stepper<'_>,
    entry: &mut Entry,
    (place, sent): (PlaceId, TimeMs),
    answer: &WishAnswer,
) {
    let present_boot = st
        .state
        .presence
        .get(&place)
        .and_then(|presence| presence.boot);
    let WishAnswer::Held {
        duration,
        holder_boot,
    } = answer
    else {
        entry.failed_places.push(place);
        entry.removal = None;
        return;
    };
    if present_boot != Some(*holder_boot) {
        st.failure(Failure::HoldUnknown { place });
        return;
    }
    let grant = HoldGrant {
        sent,
        duration: *duration,
        boot: *holder_boot,
    };
    if let Some(job) = entry.removal.as_mut() {
        for witness in job
            .witnesses
            .iter_mut()
            .filter(|witness| witness.place == place)
        {
            witness.hold = Some(grant);
            witness.checked = false;
        }
    }
}

/// A witness's check came back: intact counts it, anything else drops the witnesses.
pub fn witness_checked(entry: &mut Entry, place: PlaceId, intact: bool) {
    if !intact {
        entry.removal = None;
        return;
    }
    if let Some(job) = entry.removal.as_mut() {
        for witness in job
            .witnesses
            .iter_mut()
            .filter(|witness| witness.place == place)
        {
            witness.checked = true;
        }
    }
}

/// The removal was answered. A copy removed is journaled, even when the answer came after its
/// last moment: then the edge broke its contract, and an event says so.
pub fn on_remove(
    st: &mut Stepper<'_>,
    entry: &mut Entry,
    (place, not_after): (PlaceId, TimeMs),
    answer: &WishAnswer,
) {
    entry.removal = None;
    if *answer != WishAnswer::Removed {
        entry.failed_places.push(place);
        let object = entry.record.object;
        st.failure(Failure::RemovalWaiting {
            object,
            reason: "the removal was refused or failed",
        });
        return;
    }
    let object = entry.record.object;
    st.fact_for(entry, Fact::Removed { object, place });
    if st.now() > not_after {
        st.emit(EventKind::RemovalLate { object, place });
    }
}
