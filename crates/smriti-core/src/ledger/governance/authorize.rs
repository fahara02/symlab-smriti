//! Whether a removal may be authorized. Two flows: at the end of an object's retention its
//! copies go everywhere; when a place is left, the copy there goes. Both need no hold, no
//! protective rule, the distinct approvers the policy asks for, and every copy reachable unless
//! a person decided otherwise. Leaving needs more: verified copies on distinct other devices,
//! one of them offline, never fewer than guarantee 5's floor, and the policy still met after.
//! A refusal is one reason of a closed list.

use std::collections::BTreeSet;

use crate::base::ids::{ObjectId, PlaceId};
use crate::ledger::count::is_fresh;
use crate::ledger::governance::estate::{
    Effective, Estate, effective, meets, nodes_on, offline_devices,
};
use crate::model::domain::DomainLevel;
use crate::model::governance::certificate::{
    LeftCopy, LeftReason, PersonOverride, RemovalAuthorization, RemovalCause,
};
use crate::model::governance::selector::Labels;
use crate::model::governance::settings::GovernanceKey;
use crate::model::governance::words::PersonId;
use crate::model::object::{CopyState, ObjectRecord};

/// Why an object was left out of a removal (or of a dry run's count).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeftOutReason {
    /// The index has no such object.
    UnknownObject,
    /// The place is not declared.
    UnknownPlace,
    /// A named hold covers it.
    Held,
    /// A protective rule matches it.
    Protected,
    /// It has no retention end.
    NoRetention,
    /// Its retention has not ended.
    RetentionNotEnded,
    /// A removal of it is already authorized and not yet certified.
    AlreadyAuthorized,
    /// Fewer distinct approvers than the policy asks for.
    TooFewApprovers,
    /// A copy's place is not reachable and no person decided to go on.
    CopyUnreachable,
    /// The place to leave has no copy of it.
    NoCopyThere,
    /// The place to leave is mostly away: nothing is removed from it automatically.
    OfflineOnlyPlace,
    /// Its rule's moment to leave the place has not come.
    LeaveNotYet,
    /// Too few fresh copies on distinct other devices, or at other sites, to leave.
    TooFewCopiesElsewhere,
    /// No fresh copy elsewhere at an offline place.
    NoOfflineCopyElsewhere,
    /// Leaving would put it below what its rules want.
    BelowPolicy,
    /// No copy of it can be removed.
    NothingToRemove,
}

/// A person's request to remove, as the host passes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalAsk {
    /// The object.
    pub object: ObjectId,
    /// Why: the end of its retention, or a place to leave.
    pub cause: RemovalCause,
    /// The approvers, by the ids the host checked. Counted once each.
    pub approvers: Vec<PersonId>,
    /// A person's decision to go on although a copy is not reachable.
    pub unreachable_override: Option<PersonOverride>,
}

/// The approvers counted once each, sorted.
#[must_use]
pub fn distinct_approvers(approvers: &[PersonId]) -> Vec<PersonId> {
    let distinct: BTreeSet<&PersonId> = approvers.iter().collect();
    distinct.into_iter().cloned().collect()
}

/// Authorizes a removal, or says why not.
///
/// # Errors
/// The first reason the removal may not run.
pub fn authorize(
    record: &ObjectRecord,
    labels: &Labels,
    estate: &Estate<'_>,
    ask: &RemovalAsk,
) -> Result<RemovalAuthorization, LeftOutReason> {
    let want = effective(estate.book.policy(), labels);
    common_checks(record, labels, estate, (&want, ask))?;
    let approvers = distinct_approvers(&ask.approvers);
    let wait = estate.book.settings().get(GovernanceKey::PurgeWaitMs);
    let (places, left) = match ask.cause {
        RemovalCause::EndOfRetention => everywhere(record, estate, ask)?,
        RemovalCause::LeavePlace(place) => leave(record, estate, (&want, ask), place)?,
    };
    Ok(RemovalAuthorization {
        cause: ask.cause,
        places,
        left,
        approvers,
        unreachable_override: ask.unreachable_override.clone(),
        at: estate.today,
        purge_not_before: estate.today.plus(wait),
    })
}

/// The checks both flows make: no open authorization, no hold, no protective rule, approvers.
fn common_checks(
    record: &ObjectRecord,
    labels: &Labels,
    estate: &Estate<'_>,
    (want, ask): (&Effective, &RemovalAsk),
) -> Result<(), LeftOutReason> {
    if record.governance.authorization.is_some() {
        return Err(LeftOutReason::AlreadyAuthorized);
    }
    // A person's hold on the object (a decision) blocks as a named hold does.
    if record.held || !estate.book.blocking_holds(record, labels).is_empty() {
        return Err(LeftOutReason::Held);
    }
    if want.protective.is_some() {
        return Err(LeftOutReason::Protected);
    }
    let needed = usize::from(estate.book.policy().approvers_min);
    if distinct_approvers(&ask.approvers).len() < needed {
        return Err(LeftOutReason::TooFewApprovers);
    }
    Ok(())
}

/// The copies of the object not removed yet, by place.
fn live_places(record: &ObjectRecord) -> impl Iterator<Item = PlaceId> + '_ {
    record
        .copies
        .iter()
        .filter(|copy| copy.state != CopyState::Removed)
        .map(|copy| copy.place)
}

/// The places to remove at the end of the retention, and the copies left.
fn everywhere(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    ask: &RemovalAsk,
) -> Result<(Vec<PlaceId>, Vec<LeftCopy>), LeftOutReason> {
    if !record.governance.retention_ended(estate.today) {
        return Err(match record.governance.retention_until {
            None => LeftOutReason::NoRetention,
            Some(_) => LeftOutReason::RetentionNotEnded,
        });
    }
    let mut places = Vec::new();
    let mut left = Vec::new();
    for place in live_places(record) {
        let offline = estate
            .table
            .place(place)
            .is_none_or(|each| each.offline_only);
        if offline {
            left.push(LeftCopy {
                place,
                reason: LeftReason::OfflineOnly,
            });
        } else if !estate.reachable.contains(&place) {
            if ask.unreachable_override.is_none() {
                return Err(LeftOutReason::CopyUnreachable);
            }
            left.push(LeftCopy {
                place,
                reason: LeftReason::Unreachable,
            });
        } else {
            places.push(place);
        }
    }
    if places.is_empty() {
        return Err(LeftOutReason::NothingToRemove);
    }
    Ok((places, left))
}

/// The place to leave, after the checks of leaving.
fn leave(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    (want, ask): (&Effective, &RemovalAsk),
    place: PlaceId,
) -> Result<(Vec<PlaceId>, Vec<LeftCopy>), LeftOutReason> {
    let declared = estate
        .table
        .place(place)
        .ok_or(LeftOutReason::UnknownPlace)?;
    if !live_places(record).any(|each| each == place) {
        return Err(LeftOutReason::NoCopyThere);
    }
    if declared.offline_only {
        return Err(LeftOutReason::OfflineOnlyPlace);
    }
    let rule_waits = want
        .leave
        .is_some_and(|rule| rule.place == place && estate.today < rule.not_before);
    if rule_waits {
        return Err(LeftOutReason::LeaveNotYet);
    }
    let unreachable = live_places(record).any(|each| !estate.reachable.contains(&each));
    let place_away = !estate.reachable.contains(&place);
    if place_away || (unreachable && ask.unreachable_override.is_none()) {
        return Err(LeftOutReason::CopyUnreachable);
    }
    let mut reachable = record.clone();
    reachable
        .copies
        .retain(|copy| estate.reachable.contains(&copy.place));
    elsewhere(&reachable, estate, want, place)?;
    Ok((vec![place], Vec::new()))
}

/// The copies elsewhere leaving needs, counted at reachable places only: distinct other
/// devices (the rule's number, never below the floor), the floor's other sites, one offline,
/// and the policy still met.
fn elsewhere(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    want: &Effective,
    place: PlaceId,
) -> Result<(), LeftOutReason> {
    let asked = want
        .leave
        .filter(|rule| rule.place == place)
        .map_or(0, |rule| u64::from(rule.copies_elsewhere));
    let devices_min = asked.max(estate.floor.devices_min);
    let devices = other_devices(record, estate, place);
    let sites = other_sites(record, estate, place);
    if devices < devices_min || sites < estate.floor.other_sites_min {
        return Err(LeftOutReason::TooFewCopiesElsewhere);
    }
    if offline_devices(record, estate, Some(place)) < 1 {
        return Err(LeftOutReason::NoOfflineCopyElsewhere);
    }
    if !meets(record, estate, want, Some(place)) {
        return Err(LeftOutReason::BelowPolicy);
    }
    Ok(())
}

/// Fresh copies on devices other than the device of `place`.
fn other_devices(record: &ObjectRecord, estate: &Estate<'_>, place: PlaceId) -> u64 {
    let own = estate.table.node_at(place, DomainLevel::Device);
    let all = nodes_on(record, estate, (DomainLevel::Device, None), Some(place));
    let shared = record.copies.iter().any(|copy| {
        copy.place != place
            && is_fresh(copy, estate.table, estate.now)
            && estate.table.node_at(copy.place, DomainLevel::Device) == own
    });
    all.saturating_sub(u64::from(shared))
}

/// Fresh copies at sites other than the site of `place`, distinct sites.
fn other_sites(record: &ObjectRecord, estate: &Estate<'_>, place: PlaceId) -> u64 {
    let own = estate.table.node_at(place, DomainLevel::Site);
    let all = nodes_on(record, estate, (DomainLevel::Site, None), Some(place));
    let shared = record.copies.iter().any(|copy| {
        copy.place != place
            && is_fresh(copy, estate.table, estate.now)
            && estate.table.node_at(copy.place, DomainLevel::Site) == own
    });
    all.saturating_sub(u64::from(shared))
}
