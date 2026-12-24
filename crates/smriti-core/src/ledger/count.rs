//! Counting copies by what fails together (guarantee 4). A copy counts once per distinct domain
//! node at the counting level, and only if it was verified within its place's maximum age.
//! Two folders on one disk, a striped box and a place whose path is not declared add nothing.

use std::collections::BTreeSet;

use crate::base::ids::{DomainId, PlaceId};
use crate::base::units::TimeMs;
use crate::model::domain::DomainLevel;
use crate::model::object::{CopyRecord, CopyState, ObjectRecord};
use crate::model::places::PlaceTable;

/// What a removal needs besides the person's approval: checked copies on this many distinct
/// devices other than the removed copy's, this many of them at another site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemovalRule {
    /// Distinct devices.
    pub devices_min: u64,
    /// Of them, at a site other than the removed copy's.
    pub other_sites_min: u64,
}

/// True when the copy was verified within its place's maximum age at `now`.
#[must_use]
pub fn is_fresh(copy: &CopyRecord, table: &PlaceTable, now: TimeMs) -> bool {
    let CopyState::Verified { at } = copy.state else {
        return false;
    };
    table
        .place(copy.place)
        .is_some_and(|place| now.since(at) <= place.check_age_max)
}

/// The distinct nodes at `level` of the object's fresh copies.
#[must_use]
pub fn valid_nodes(
    record: &ObjectRecord,
    table: &PlaceTable,
    level: DomainLevel,
    now: TimeMs,
) -> BTreeSet<DomainId> {
    record
        .copies
        .iter()
        .filter(|copy| is_fresh(copy, table, now))
        .filter_map(|copy| table.node_at(copy.place, level))
        .collect()
}

/// The number of valid copies: distinct nodes at `level` of fresh copies.
#[must_use]
pub fn valid_count(
    record: &ObjectRecord,
    table: &PlaceTable,
    level: DomainLevel,
    now: TimeMs,
) -> u64 {
    u64::try_from(valid_nodes(record, table, level, now).len()).unwrap_or(u64::MAX)
}

/// The places to hold and check as witnesses of removing the copy at `removal`, or none when
/// the copies cannot meet the rule. Candidates are verified copies at places `usable` says yes
/// to, on a device other than the removed copy's. Copies at another site are taken first, then
/// any others, each device once, lowest place id first: since every device sits at one site,
/// this finds a set whenever one exists.
#[must_use]
pub fn witnesses(
    record: &ObjectRecord,
    table: &PlaceTable,
    removal: PlaceId,
    (rule, usable): (RemovalRule, &dyn Fn(PlaceId) -> bool),
) -> Option<Vec<PlaceId>> {
    let removed_device = table.node_at(removal, DomainLevel::Device)?;
    let removed_site = table.node_at(removal, DomainLevel::Site)?;
    let candidates: Vec<(PlaceId, DomainId, DomainId)> = record
        .copies
        .iter()
        .filter(|copy| copy.place != removal && usable(copy.place))
        .filter(|copy| matches!(copy.state, CopyState::Verified { .. }))
        .filter_map(|copy| {
            let device = table.node_at(copy.place, DomainLevel::Device)?;
            let site = table.node_at(copy.place, DomainLevel::Site)?;
            (device != removed_device).then_some((copy.place, device, site))
        })
        .collect();
    let mut chosen: Vec<(PlaceId, DomainId)> = Vec::new();
    let other_site = candidates
        .iter()
        .filter(|(_, _, site)| *site != removed_site);
    take_distinct(&mut chosen, other_site, rule.other_sites_min);
    let enough_sites = count_of(&chosen) >= rule.other_sites_min;
    take_distinct(&mut chosen, candidates.iter(), rule.devices_min);
    let enough = enough_sites && count_of(&chosen) >= rule.devices_min;
    enough.then(|| chosen.into_iter().map(|(place, _)| place).collect())
}

/// Adds candidates on devices not chosen yet until `chosen` holds `up_to`.
fn take_distinct<'a>(
    chosen: &mut Vec<(PlaceId, DomainId)>,
    candidates: impl Iterator<Item = &'a (PlaceId, DomainId, DomainId)>,
    up_to: u64,
) {
    for (place, device, _) in candidates {
        if count_of(chosen) >= up_to {
            return;
        }
        if !chosen.iter().any(|(_, taken)| taken == device) {
            chosen.push((*place, *device));
        }
    }
}

/// The length of a list as a count.
fn count_of<T>(list: &[T]) -> u64 {
    u64::try_from(list.len()).unwrap_or(u64::MAX)
}

/// The place a repair writes the next copy to, by the plain rule: a place `usable` says yes to,
/// with no good copy there, on a node at `level` that no fresh copy covers yet; the lowest place
/// id. None when no place would raise the count.
#[must_use]
pub fn repair_target(
    record: &ObjectRecord,
    table: &PlaceTable,
    (level, now): (DomainLevel, TimeMs),
    usable: &dyn Fn(PlaceId) -> bool,
) -> Option<PlaceId> {
    let covered = valid_nodes(record, table, level, now);
    table
        .places()
        .map(|place| place.place)
        .filter(|place| usable(*place))
        .filter(|place| {
            matches!(
                record.copy_at(*place),
                None | Some(CopyState::Missing { .. } | CopyState::SetAside)
            )
        })
        .find(|place| {
            table
                .node_at(*place, level)
                .is_some_and(|node| !covered.contains(&node))
        })
}
