//! Settings: the host writes a `SettingsDraft`, `Settings::check` turns it into `Settings`, a
//! different type. An archive opens only from checked settings; the check reports every problem
//! at once.

use crate::base::ids::PlaceId;
use crate::base::units::DurationMs;
use crate::model::defaults::{self, Bound};
use crate::model::domain::DomainLevel;

/// Settings as the host writes them. Every number has its default and range in `defaults`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SettingsDraft {
    /// The id this engine writes journal records under: the UUID of its home place.
    pub writer: PlaceId,
    /// See `defaults::WINDOW_ENTRIES_MAX`.
    pub window_entries_max: u64,
    /// See `defaults::QUEUE_SLOTS_MAX`.
    pub queue_slots_max: u64,
    /// See `defaults::INCOMING_SLOTS_MAX`.
    pub incoming_slots_max: u64,
    /// See `defaults::PLACES_MAX`.
    pub places_max: u64,
    /// See `defaults::DOMAIN_NODES_MAX`.
    pub domain_nodes_max: u64,
    /// See `defaults::JOURNAL_BATCH_FACTS_MAX`.
    pub journal_batch_facts_max: u64,
    /// See `defaults::JOURNAL_COPIES_MIN`.
    pub journal_copies_min: u64,
    /// See `defaults::SCAN_BATCH_MAX`.
    pub scan_batch_max: u64,
    /// See `defaults::WISH_DEADLINE_MS`.
    pub wish_deadline_ms: u64,
    /// See `defaults::HOLD_MS`.
    pub hold_ms: u64,
    /// See `defaults::HOLD_MARGIN_MS`.
    pub hold_margin_ms: u64,
    /// See `defaults::COPIES_TARGET`.
    pub copies_target: u64,
    /// The level at which copies are counted: once per distinct node of this level.
    pub count_level: DomainLevel,
    /// See `defaults::REMOVAL_DEVICES_MIN`.
    pub removal_devices_min: u64,
    /// See `defaults::REMOVAL_OTHER_SITES_MIN`.
    pub removal_other_sites_min: u64,
    /// See `defaults::CHECK_LEAD_MS`.
    pub check_lead_ms: u64,
    /// See `defaults::SCAN_IDLE_MS`.
    pub scan_idle_ms: u64,
    /// Turns of the scheduler's cycle, in the order of `WorkClass::ALL`.
    pub shares: [u64; 4],
    /// See `defaults::WRITE_ATTEMPTS_MAX`.
    pub write_attempts_max: u64,
}

impl SettingsDraft {
    /// A draft with every default, writing under `writer`.
    #[must_use]
    pub fn new(writer: PlaceId) -> SettingsDraft {
        SettingsDraft {
            writer,
            window_entries_max: defaults::WINDOW_ENTRIES_MAX.default,
            queue_slots_max: defaults::QUEUE_SLOTS_MAX.default,
            incoming_slots_max: defaults::INCOMING_SLOTS_MAX.default,
            places_max: defaults::PLACES_MAX.default,
            domain_nodes_max: defaults::DOMAIN_NODES_MAX.default,
            journal_batch_facts_max: defaults::JOURNAL_BATCH_FACTS_MAX.default,
            journal_copies_min: defaults::JOURNAL_COPIES_MIN.default,
            scan_batch_max: defaults::SCAN_BATCH_MAX.default,
            wish_deadline_ms: defaults::WISH_DEADLINE_MS.default,
            hold_ms: defaults::HOLD_MS.default,
            hold_margin_ms: defaults::HOLD_MARGIN_MS.default,
            copies_target: defaults::COPIES_TARGET.default,
            count_level: DomainLevel::Device,
            removal_devices_min: defaults::REMOVAL_DEVICES_MIN.default,
            removal_other_sites_min: defaults::REMOVAL_OTHER_SITES_MIN.default,
            check_lead_ms: defaults::CHECK_LEAD_MS.default,
            scan_idle_ms: defaults::SCAN_IDLE_MS.default,
            shares: [
                defaults::SHARE_NEW.default,
                defaults::SHARE_PERSON.default,
                defaults::SHARE_REPAIR.default,
                defaults::SHARE_CHECK.default,
            ],
            write_attempts_max: defaults::WRITE_ATTEMPTS_MAX.default,
        }
    }
}

/// One problem the settings check found.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsProblem {
    /// A number outside its range.
    OutOfRange {
        /// The setting's name.
        name: &'static str,
        /// The value given.
        value: u64,
    },
    /// Two settings that do not fit together.
    Mismatch {
        /// What does not fit.
        rule: &'static str,
    },
}

/// Checked settings. Made only by `Settings::check`; frozen for one run of the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    values: SettingsDraft,
}

impl Settings {
    /// Checks every value against its range and the values against each other.
    ///
    /// # Errors
    /// Every problem found, at once.
    pub fn check(draft: &SettingsDraft) -> Result<Settings, Vec<SettingsProblem>> {
        let mut problems: Vec<SettingsProblem> = ranges(draft)
            .into_iter()
            .filter(|(bound, value)| !bound.allows(*value))
            .map(|(bound, value)| SettingsProblem::OutOfRange {
                name: bound.name,
                value,
            })
            .collect();
        problems.extend(mismatches(draft));
        if problems.is_empty() {
            Ok(Settings {
                values: draft.clone(),
            })
        } else {
            Err(problems)
        }
    }

    /// The checked values.
    #[must_use]
    pub fn values(&self) -> &SettingsDraft {
        &self.values
    }

    /// The time a wish has.
    #[must_use]
    pub fn wish_deadline(&self) -> DurationMs {
        DurationMs(self.values.wish_deadline_ms)
    }
}

/// Every numeric setting with its bound.
fn ranges(draft: &SettingsDraft) -> Vec<(Bound, u64)> {
    let [new, person, repair, check] = draft.shares;
    vec![
        (defaults::WINDOW_ENTRIES_MAX, draft.window_entries_max),
        (defaults::QUEUE_SLOTS_MAX, draft.queue_slots_max),
        (defaults::INCOMING_SLOTS_MAX, draft.incoming_slots_max),
        (defaults::PLACES_MAX, draft.places_max),
        (defaults::DOMAIN_NODES_MAX, draft.domain_nodes_max),
        (
            defaults::JOURNAL_BATCH_FACTS_MAX,
            draft.journal_batch_facts_max,
        ),
        (defaults::JOURNAL_COPIES_MIN, draft.journal_copies_min),
        (defaults::SCAN_BATCH_MAX, draft.scan_batch_max),
        (defaults::WISH_DEADLINE_MS, draft.wish_deadline_ms),
        (defaults::HOLD_MS, draft.hold_ms),
        (defaults::HOLD_MARGIN_MS, draft.hold_margin_ms),
        (defaults::COPIES_TARGET, draft.copies_target),
        (defaults::REMOVAL_DEVICES_MIN, draft.removal_devices_min),
        (
            defaults::REMOVAL_OTHER_SITES_MIN,
            draft.removal_other_sites_min,
        ),
        (defaults::CHECK_LEAD_MS, draft.check_lead_ms),
        (defaults::SCAN_IDLE_MS, draft.scan_idle_ms),
        (defaults::SHARE_NEW, new),
        (defaults::SHARE_PERSON, person),
        (defaults::SHARE_REPAIR, repair),
        (defaults::SHARE_CHECK, check),
        (defaults::WRITE_ATTEMPTS_MAX, draft.write_attempts_max),
    ]
}

/// The pairs of settings that do not fit together.
fn mismatches(draft: &SettingsDraft) -> Vec<SettingsProblem> {
    let hundredth = draft.hold_ms.checked_div(100).unwrap_or(0);
    let half = draft.hold_ms.checked_div(2).unwrap_or(0);
    let rules = [
        (
            draft.hold_margin_ms >= hundredth,
            "hold_margin_ms >= hold_ms / 100",
        ),
        (draft.hold_margin_ms < half, "hold_margin_ms < hold_ms / 2"),
        (
            draft.hold_ms > draft.wish_deadline_ms,
            "hold_ms > wish_deadline_ms",
        ),
        (
            draft.removal_other_sites_min <= draft.removal_devices_min,
            "removal_other_sites_min <= removal_devices_min",
        ),
        (
            draft.writer != PlaceId::default(),
            "writer is not the zero UUID",
        ),
    ];
    rules
        .into_iter()
        .filter(|(holds, _)| !holds)
        .map(|(_, rule)| SettingsProblem::Mismatch { rule })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Settings, SettingsDraft, SettingsProblem};
    use crate::base::ids::PlaceId;

    // covers: REQ-BOUND-001
    #[test]
    fn every_problem_is_reported_at_once() {
        let mut draft = SettingsDraft::new(PlaceId([1; 16]));
        draft.window_entries_max = 0;
        draft.removal_devices_min = 1;
        draft.hold_margin_ms = draft.hold_ms;
        let problems = Settings::check(&draft).unwrap_err();
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert!(problems.contains(&SettingsProblem::OutOfRange {
            name: "removal_devices_min",
            value: 1
        }));
        assert!(Settings::check(&SettingsDraft::new(PlaceId([1; 16]))).is_ok());
    }
}
