//! The controller's settings, checked before it starts.

use std::collections::BTreeSet;

use smriti_core::PlaceId;

use crate::bucket::Cap;
use crate::class::Class;
use crate::error::ConfigProblem;
use crate::settings::AlertSettings;
use crate::window::{LocalOffset, Scope, WindowRule};

/// The settings of a controller.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ControlConfig {
    /// Turns of each class in one cycle, in the order of [`Class::ALL`]; each at least 1.
    pub shares: [u64; 5],
    /// Slots of each class's queue.
    pub queue_slots: u64,
    /// Jobs held at once; the oldest closed job is forgotten to make room.
    pub jobs_max: u64,
    /// The largest ticket, in bytes: it bounds the wait for the cap.
    pub ticket_bytes_max: u64,
    /// The cap on all tickets together, if any.
    pub cap: Option<Cap>,
    /// Caps on the tickets of one place.
    pub place_caps: Vec<(PlaceId, Cap)>,
    /// Time windows, at most one rule per class and per place.
    pub windows: Vec<WindowRule>,
    /// The local day.
    pub offset: LocalOffset,
    /// A progress record is written after this many items of a job, at least 1.
    pub checkpoint_items: u64,
    /// The thresholds of the alerts.
    pub alerts: AlertSettings,
}

impl Default for ControlConfig {
    fn default() -> Self {
        ControlConfig {
            shares: [4, 2, 2, 1, 1],
            queue_slots: 8_192,
            jobs_max: 64,
            ticket_bytes_max: 68_719_476_736,
            cap: None,
            place_caps: Vec::new(),
            windows: Vec::new(),
            offset: LocalOffset::default(),
            checkpoint_items: 256,
            alerts: AlertSettings::default(),
        }
    }
}

impl ControlConfig {
    /// Checks every setting.
    ///
    /// # Errors
    /// The first problem found.
    pub fn check(&self) -> Result<(), ConfigProblem> {
        if let Some((class, _)) = Class::ALL
            .iter()
            .zip(self.shares)
            .find(|(_, share)| *share == 0)
        {
            return Err(ConfigProblem::ZeroShare(*class));
        }
        if self.queue_slots == 0 {
            return Err(ConfigProblem::ZeroQueue);
        }
        if self.jobs_max == 0 {
            return Err(ConfigProblem::ZeroJobs);
        }
        if self.checkpoint_items == 0 {
            return Err(ConfigProblem::ZeroCheckpoint);
        }
        if self.ticket_bytes_max == 0 {
            return Err(ConfigProblem::ZeroTicketMax);
        }
        let caps = self
            .cap
            .iter()
            .chain(self.place_caps.iter().map(|(_, cap)| cap));
        caps.copied().try_for_each(check_cap)?;
        self.offset.check()?;
        self.check_windows()
    }

    /// Checks the window rules: each valid, one per scope.
    fn check_windows(&self) -> Result<(), ConfigProblem> {
        let mut classes = BTreeSet::new();
        let mut places = BTreeSet::new();
        for rule in &self.windows {
            rule.check()?;
            let fresh = match rule.scope {
                Scope::Class(class) => classes.insert(class),
                Scope::Place(place) => places.insert(place),
            };
            if !fresh {
                return Err(ConfigProblem::DuplicateWindowRule);
            }
        }
        Ok(())
    }

    /// The rule for a scope, if any.
    #[must_use]
    pub fn rule(&self, scope: Scope) -> Option<&WindowRule> {
        self.windows.iter().find(|rule| rule.scope == scope)
    }
}

/// Checks one cap.
fn check_cap(cap: Cap) -> Result<(), ConfigProblem> {
    if cap.bytes_per_second == 0 {
        return Err(ConfigProblem::ZeroRate);
    }
    if cap.burst_bytes == 0 {
        return Err(ConfigProblem::ZeroBurst);
    }
    Ok(())
}
