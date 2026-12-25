//! The health gate: a probe the host supplies, asked at a stated interval, that holds the
//! classes it names while it fails, with a typed reason. The controller never runs a command of
//! its own: a host that wants one wraps it in a probe.

use smriti_core::{DurationMs, TimeMs};

use crate::class::{Class, ClassSet};

/// Why a probe fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GateReason {
    /// Too little free space where work would write.
    LowSpace,
    /// The machine is too busy.
    HighLoad,
    /// The machine runs on a battery.
    OnBattery,
    /// The link to another place or engine is down.
    LinkDown,
    /// A person declared a quiet time.
    Quiet,
    /// The probe itself could not decide; it counts as failing.
    ProbeFailed,
}

impl GateReason {
    /// The short name used in reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            GateReason::LowSpace => "low-space",
            GateReason::HighLoad => "high-load",
            GateReason::OnBattery => "on-battery",
            GateReason::LinkDown => "link-down",
            GateReason::Quiet => "quiet",
            GateReason::ProbeFailed => "probe-failed",
        }
    }
}

/// What a probe says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    /// Work may go on.
    Sound,
    /// The gate's classes wait.
    Failing(GateReason),
}

/// A health probe the host supplies. It is asked with the engine's moment and should answer
/// quickly; the answer holds until the next time it is asked.
pub trait HealthProbe {
    /// The health at `now`.
    fn probe(&mut self, now: TimeMs) -> Health;
}

/// The id of a gate: its place in the order gates were added, from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GateId(pub u32);

/// A gate as the host declares it.
pub struct GateSpec {
    /// The classes it holds while failing.
    pub classes: ClassSet,
    /// How often it is asked.
    pub every: DurationMs,
    /// The probe.
    pub probe: Box<dyn HealthProbe>,
}

/// A gate as the controller holds it.
pub struct Gate {
    spec: GateSpec,
    health: Health,
    since: TimeMs,
    next_probe: TimeMs,
}

/// What a gate shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateView {
    /// Its id.
    pub id: GateId,
    /// The classes it holds while failing.
    pub classes: ClassSet,
    /// Its last answer.
    pub health: Health,
    /// Since when it has given that answer.
    pub since: TimeMs,
}

impl Gate {
    /// A gate to be asked first at `now`; sound until then.
    #[must_use]
    pub fn new(spec: GateSpec, now: TimeMs) -> Gate {
        Gate {
            spec,
            health: Health::Sound,
            since: now,
            next_probe: now,
        }
    }

    /// Asks the probe when it is due at `now`.
    pub fn poll(&mut self, now: TimeMs) {
        if !self.next_probe.has_come(now) {
            return;
        }
        let health = self.spec.probe.probe(now);
        if health != self.health {
            self.health = health;
            self.since = now;
        }
        self.next_probe = now.after(DurationMs(self.spec.every.0.max(1)));
    }

    /// The reason the gate holds `class`, if it does.
    #[must_use]
    pub fn holds(&self, class: Class) -> Option<GateReason> {
        match self.health {
            Health::Failing(reason) if self.spec.classes.contains(class) => Some(reason),
            Health::Failing(_) | Health::Sound => None,
        }
    }

    /// When the gate is next asked.
    #[must_use]
    pub fn next_probe(&self) -> TimeMs {
        self.next_probe
    }

    /// What the gate shows.
    #[must_use]
    pub fn view(&self, id: GateId) -> GateView {
        GateView {
            id,
            classes: self.spec.classes,
            health: self.health,
            since: self.since,
        }
    }
}
