//! The plain repair rule and the checks due. Repairs go to the objects with the fewest valid
//! copies first, then the oldest check; the loss-risk number never orders them (DESIGN.md,
//! "Decisions from review").

use crate::base::ids::PlaceId;
use crate::base::units::{DurationMs, TimeMs};
use crate::ledger::count::valid_count;
use crate::model::domain::DomainLevel;
use crate::model::object::{CopyState, ObjectRecord};
use crate::model::places::PlaceTable;

/// The key a repair scan sorts by: smaller first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RepairRank {
    /// Valid copies.
    pub valid: u64,
    /// The oldest read of any copy; the start of time when there is none.
    pub oldest_check: TimeMs,
}

/// The object's repair rank, when it is below `target` valid copies; none otherwise.
#[must_use]
pub fn repair_rank(
    record: &ObjectRecord,
    table: &PlaceTable,
    (level, target): (DomainLevel, u64),
    now: TimeMs,
) -> Option<RepairRank> {
    let valid = valid_count(record, table, level, now);
    if valid >= target {
        return None;
    }
    let oldest_check = record
        .copies
        .iter()
        .filter_map(|copy| copy.state.at())
        .min()
        .unwrap_or_default();
    Some(RepairRank {
        valid,
        oldest_check,
    })
}

/// The first copy, by place id, whose check falls due by `now`: verified longer ago than its
/// place's maximum age less `lead`. Damaged, missing, set-aside and removed copies are for
/// repair, not for checks.
#[must_use]
pub fn check_due(
    record: &ObjectRecord,
    table: &PlaceTable,
    now: TimeMs,
    lead: DurationMs,
) -> Option<PlaceId> {
    record.copies.iter().find_map(|copy| {
        let CopyState::Verified { at } = copy.state else {
            return None;
        };
        let place = table.place(copy.place)?;
        let due_after = DurationMs(place.check_age_max.0.saturating_sub(lead.0));
        (now.since(at) >= due_after).then_some(copy.place)
    })
}

/// True when the copy at `place` is verified by a read that began before `requested`: a
/// person's request to check every copy at the place (`Command::CheckPlace`) makes it due.
#[must_use]
pub fn place_check_due(record: &ObjectRecord, place: PlaceId, requested: TimeMs) -> bool {
    matches!(record.copy_at(place), Some(CopyState::Verified { at }) if at < requested)
}
