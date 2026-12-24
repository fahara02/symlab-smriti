//! Loss risk as a number, shown and never steering (DESIGN.md, "New" 1). Each object's chance of
//! loss in the next year comes from its copies: each copy is lost with its place's yearly
//! failure chance, or unseen damage growing with the time since its check; sites and devices
//! are common shocks. The tree makes the sum exact without enumeration: copies under one device
//! are lost together if the device is, and so on up. Whole numbers only, in parts per billion.
//! No planning code reads it; an attack test proves that changing every rate changes no wish.

use std::collections::BTreeMap;

use crate::base::ids::DomainId;
use crate::base::units::{ByteCount, PartsPerBillion, TimeMs};
use crate::model::domain::DomainLevel;
use crate::model::object::{CopyRecord, CopyState, ObjectRecord};
use crate::model::places::PlaceTable;

/// Milliseconds in a year of 365 days.
const YEAR_MS: u64 = 31_536_000_000;
/// The most nines shown: a chance below one in a billion shows as nine.
const NINES_MAX: u32 = 9;

/// The chance the object is lost within a year, judged at `now`.
#[must_use]
pub fn loss_chance(record: &ObjectRecord, table: &PlaceTable, now: TimeMs) -> PartsPerBillion {
    let mut sites: BTreeMap<Option<DomainId>, BTreeMap<Option<DomainId>, PartsPerBillion>> =
        BTreeMap::new();
    for copy in record
        .copies
        .iter()
        .filter(|copy| copy.state != CopyState::Removed)
    {
        let site = table.node_at(copy.place, DomainLevel::Site);
        let device = table.node_at(copy.place, DomainLevel::Device);
        let devices = sites.entry(site).or_default();
        let all_lost = devices.entry(device).or_insert(PartsPerBillion::CERTAIN);
        *all_lost = times(*all_lost, copy_loss(copy, table, now));
    }
    sites
        .iter()
        .map(|(site, devices)| {
            let under = devices
                .iter()
                .map(|(device, lost)| with_shock(table, *device, *lost))
                .fold(PartsPerBillion::CERTAIN, times);
            with_shock(table, *site, under)
        })
        .fold(PartsPerBillion::CERTAIN, times)
}

/// The chance one copy is lost within a year.
fn copy_loss(copy: &CopyRecord, table: &PlaceTable, now: TimeMs) -> PartsPerBillion {
    let (CopyState::Verified { at }, Some(place)) = (copy.state, table.place(copy.place)) else {
        return PartsPerBillion::CERTAIN;
    };
    let age_ms = now.since(at).0.min(YEAR_MS);
    let unseen = scale(place.damage_ppb_year, age_ms, YEAR_MS);
    let damage = PartsPerBillion(place.damage_ppb_year.0.saturating_add(unseen.0));
    either(place.failure_ppb_year, damage)
}

/// The chance everything under a node is lost: the node's own shock, or else all of it.
fn with_shock(
    table: &PlaceTable,
    node: Option<DomainId>,
    all_lost: PartsPerBillion,
) -> PartsPerBillion {
    let shock = node
        .and_then(|node| table.domain(node))
        .map_or(PartsPerBillion::default(), |node| node.shock_ppb_year);
    either(shock, all_lost)
}

/// The chance of `first` or `second`, independent: a + b - ab.
fn either(first: PartsPerBillion, second: PartsPerBillion) -> PartsPerBillion {
    let (first, second) = (first.capped(), second.capped());
    let both = times(first, second);
    PartsPerBillion(first.0.saturating_add(second.0).saturating_sub(both.0)).capped()
}

/// The chance of both, independent.
fn times(first: PartsPerBillion, second: PartsPerBillion) -> PartsPerBillion {
    scale(
        first.capped(),
        second.capped().0,
        PartsPerBillion::CERTAIN.0,
    )
}

/// `chance × numerator / denominator`, rounded down, in 128 bits so it cannot overflow.
fn scale(chance: PartsPerBillion, numerator: u64, denominator: u64) -> PartsPerBillion {
    let product = u128::from(chance.0).saturating_mul(u128::from(numerator));
    let quotient = product.checked_div(u128::from(denominator)).unwrap_or(0);
    PartsPerBillion(u64::try_from(quotient).unwrap_or(u64::MAX)).capped()
}

/// The chance as "nines": 0 for certain loss, 3 for one in a thousand, at most 9.
#[must_use]
pub fn nines(chance: PartsPerBillion) -> u32 {
    let mut shown = 0;
    let mut limit = PartsPerBillion::CERTAIN.0;
    while shown < NINES_MAX {
        limit = limit.checked_div(10).unwrap_or(0);
        if chance.0 > limit {
            break;
        }
        shown = shown.saturating_add(1);
    }
    shown
}

/// The bytes expected lost in a year: the size times the chance.
#[must_use]
pub fn expected_loss(size: ByteCount, chance: PartsPerBillion) -> ByteCount {
    let product = u128::from(size.0).saturating_mul(u128::from(chance.capped().0));
    let quotient = product
        .checked_div(u128::from(PartsPerBillion::CERTAIN.0))
        .unwrap_or(0);
    ByteCount(u64::try_from(quotient).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::{either, nines, times};
    use crate::base::units::PartsPerBillion;

    // covers: REQ-RISK-001
    #[test]
    fn fixed_point_chances_combine_and_show_as_nines() {
        let tenth = PartsPerBillion(100_000_000);
        assert_eq!(times(tenth, tenth), PartsPerBillion(10_000_000));
        assert_eq!(either(tenth, tenth), PartsPerBillion(190_000_000));
        assert_eq!(nines(PartsPerBillion::CERTAIN), 0);
        assert_eq!(nines(PartsPerBillion(1_000_000)), 3);
        assert_eq!(nines(PartsPerBillion(0)), 9);
    }
}
