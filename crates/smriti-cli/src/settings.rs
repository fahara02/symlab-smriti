//! The `[settings]` table of the configuration: any of the core's settings, each optional; a
//! setting left out keeps the core's default. The core checks the values when it opens.

use serde::Deserialize;
use smriti_core::{DomainLevel, SettingsDraft};

/// The core's settings as the file gives them.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsSection {
    /// Objects being worked on at once.
    pub window_entries_max: Option<u64>,
    /// Slots of each work queue.
    pub queue_slots_max: Option<u64>,
    /// Offers waiting at once.
    pub incoming_slots_max: Option<u64>,
    /// Most places.
    pub places_max: Option<u64>,
    /// Most nodes of the domain tree.
    pub domain_nodes_max: Option<u64>,
    /// Most facts in one journal record.
    pub journal_batch_facts_max: Option<u64>,
    /// Places a journal record must reach.
    pub journal_copies_min: Option<u64>,
    /// Most objects one scan of the index gives.
    pub scan_batch_max: Option<u64>,
    /// The time a wish has.
    pub wish_deadline_ms: Option<u64>,
    /// How long a place is asked to hold a copy.
    pub hold_ms: Option<u64>,
    /// The margin kept on a hold.
    pub hold_margin_ms: Option<u64>,
    /// Copies each object should have.
    pub copies_target: Option<u64>,
    /// Other checked copies a removal needs, on distinct devices.
    pub removal_devices_min: Option<u64>,
    /// Of those, copies at another site.
    pub removal_other_sites_min: Option<u64>,
    /// How long before its age runs out a copy is checked.
    pub check_lead_ms: Option<u64>,
    /// The pause after a scan that found nothing new.
    pub scan_idle_ms: Option<u64>,
    /// Attempts to write one copy.
    pub write_attempts_max: Option<u64>,
    /// The level copies are counted at: `site`, `device` or `volume`.
    pub count_level: Option<String>,
    /// Turns of the scheduler's cycle: new work, a person's requests, repair, checks.
    pub shares: Option<[u64; 4]>,
}

/// Sets `slot` to `value` when the file gives one.
fn set(slot: &mut u64, value: Option<u64>) {
    if let Some(value) = value {
        *slot = value;
    }
}

impl SettingsSection {
    /// The core's draft: the defaults, with every value the file gives.
    pub fn draft(&self, draft: &mut SettingsDraft) -> Result<(), String> {
        set(&mut draft.window_entries_max, self.window_entries_max);
        set(&mut draft.queue_slots_max, self.queue_slots_max);
        set(&mut draft.incoming_slots_max, self.incoming_slots_max);
        set(&mut draft.places_max, self.places_max);
        set(&mut draft.domain_nodes_max, self.domain_nodes_max);
        set(
            &mut draft.journal_batch_facts_max,
            self.journal_batch_facts_max,
        );
        set(&mut draft.journal_copies_min, self.journal_copies_min);
        set(&mut draft.scan_batch_max, self.scan_batch_max);
        set(&mut draft.wish_deadline_ms, self.wish_deadline_ms);
        set(&mut draft.hold_ms, self.hold_ms);
        set(&mut draft.hold_margin_ms, self.hold_margin_ms);
        set(&mut draft.copies_target, self.copies_target);
        set(&mut draft.removal_devices_min, self.removal_devices_min);
        set(
            &mut draft.removal_other_sites_min,
            self.removal_other_sites_min,
        );
        set(&mut draft.check_lead_ms, self.check_lead_ms);
        set(&mut draft.scan_idle_ms, self.scan_idle_ms);
        set(&mut draft.write_attempts_max, self.write_attempts_max);
        if let Some(shares) = self.shares {
            draft.shares = shares;
        }
        if let Some(level) = &self.count_level {
            draft.count_level = level_named(level)?;
        }
        Ok(())
    }
}

/// The level named `name`.
pub fn level_named(name: &str) -> Result<DomainLevel, String> {
    match name {
        "site" => Ok(DomainLevel::Site),
        "device" => Ok(DomainLevel::Device),
        "volume" => Ok(DomainLevel::Volume),
        other => Err(format!(
            "count_level {other:?}: use \"site\", \"device\" or \"volume\""
        )),
    }
}
