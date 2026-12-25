//! Alerts: typed events raised once and cleared once. Each alert watches one level (a wait, a
//! count, a share of space) against a raise threshold and a clear threshold on the calm side of
//! it; it clears only after the level stayed calm for a quiet time. So a level that wavers
//! around the raise threshold raises once and does not flap. Pure: the host brings the levels
//! and the engine's moment; the same levels at the same moments give the same events.

use std::collections::BTreeMap;

use smriti_core::{DurationMs, PlaceId, TimeMs};

/// What an alert is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlertKind {
    /// A copy has waited longer than the threshold to be written or repaired.
    CopyWaiting,
    /// A place has been away longer than the threshold.
    PlaceAway,
    /// Copies are past their place's check age.
    CheckOverdue,
    /// Objects are below their copies target.
    BelowTarget,
    /// A place is filling: its used share passed the threshold.
    PlaceFilling,
    /// A place will be full within the threshold, by the telemetry forecast.
    PlaceFullSoon,
    /// A place shows repeated errors within a window.
    RepeatedErrors,
    /// Intake was refused for want of space.
    IntakeRefused,
}

impl AlertKind {
    /// Every kind.
    pub const ALL: [AlertKind; 8] = [
        AlertKind::CopyWaiting,
        AlertKind::PlaceAway,
        AlertKind::CheckOverdue,
        AlertKind::BelowTarget,
        AlertKind::PlaceFilling,
        AlertKind::PlaceFullSoon,
        AlertKind::RepeatedErrors,
        AlertKind::IntakeRefused,
    ];
}

/// What an alert is raised for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    /// The archive as a whole.
    Archive,
    /// One place.
    Place(PlaceId),
}

/// The identity of an alert: one kind for one subject is open at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AlertKey {
    /// The kind.
    pub kind: AlertKind,
    /// The subject.
    pub subject: Subject,
}

/// An open alert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alert {
    /// What it is.
    pub key: AlertKey,
    /// When it was raised.
    pub raised_at: TimeMs,
    /// The level that raised it.
    pub level: u64,
    /// The raise threshold then.
    pub threshold: u64,
}

/// An alert raised or cleared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertEvent {
    /// Raised.
    Raised(Alert),
    /// Cleared after its quiet time.
    Cleared {
        /// The alert as it was open.
        alert: Alert,
        /// When it cleared.
        at: TimeMs,
    },
}

/// Which way a level is worse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Worse {
    /// Higher is worse: raise at or above `raise`, calm below `clear`.
    Higher,
    /// Lower is worse: raise at or below `raise`, calm above `clear`.
    Lower,
}

/// The thresholds of one level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gauge {
    /// Which way is worse.
    pub worse: Worse,
    /// The level that raises.
    pub raise: u64,
    /// The level past which, on the calm side, the alert may clear.
    pub clear: u64,
}

impl Gauge {
    /// A gauge that raises at `raise` and calms below it (counts and waits).
    #[must_use]
    pub const fn at_least(raise: u64) -> Gauge {
        Gauge {
            worse: Worse::Higher,
            raise,
            clear: raise,
        }
    }

    /// True when the level raises.
    #[must_use]
    pub fn is_bad(&self, level: u64) -> bool {
        match self.worse {
            Worse::Higher => level >= self.raise,
            Worse::Lower => level <= self.raise,
        }
    }

    /// True when the level is on the calm side of the clear threshold.
    #[must_use]
    pub fn is_calm(&self, level: u64) -> bool {
        match self.worse {
            Worse::Higher => level < self.clear,
            Worse::Lower => level > self.clear,
        }
    }
}

/// Where alert events go, besides the buffer of [`Alerts::take_events`]. The default sink
/// keeps nothing; a host may forward events to its own channel.
pub trait AlertSink {
    /// Called once for each event, in order.
    fn deliver(&mut self, event: &AlertEvent);
}

/// The default sink: keeps nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoSink;

impl AlertSink for NoSink {
    fn deliver(&mut self, _event: &AlertEvent) {}
}

/// The state of one watched level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Track {
    open: Option<Alert>,
    calm_since: Option<TimeMs>,
}

/// Every watched level and its alert.
pub struct Alerts {
    tracks: BTreeMap<AlertKey, Track>,
    events: Vec<AlertEvent>,
    sink: Box<dyn AlertSink>,
    keys_max: usize,
}

impl Alerts {
    /// Alerts with room for `keys_max` watched levels and the default sink.
    #[must_use]
    pub fn new(keys_max: u64) -> Alerts {
        Alerts {
            tracks: BTreeMap::new(),
            events: Vec::new(),
            sink: Box::new(NoSink),
            keys_max: usize::try_from(keys_max).unwrap_or(usize::MAX),
        }
    }

    /// Sends every later event to `sink` as well.
    pub fn set_sink(&mut self, sink: Box<dyn AlertSink>) {
        self.sink = sink;
    }

    /// Takes one reading of a level at `now`: raises when it is bad and nothing is open;
    /// clears an open alert once the level stayed calm for `quiet`. A level not yet watched
    /// when the table is full is ignored while calm, and takes no room.
    pub fn observe(
        &mut self,
        now: TimeMs,
        (key, level): (AlertKey, u64),
        rule: (Gauge, DurationMs),
    ) {
        let (gauge, quiet) = rule;
        if !self.tracks.contains_key(&key) && (!gauge.is_bad(level) || self.is_full()) {
            return;
        }
        let track = self.tracks.entry(key).or_default();
        let event = step(track, now, (key, level), (gauge, quiet));
        if track.open.is_none() {
            let _calm = self.tracks.remove(&key);
        }
        if let Some(event) = event {
            self.sink.deliver(&event);
            self.events.push(event);
        }
    }

    /// Changes the number of levels watched at once; open alerts are kept.
    pub fn set_keys_max(&mut self, keys_max: u64) {
        self.keys_max = usize::try_from(keys_max).unwrap_or(usize::MAX);
    }

    /// True when no more levels can be watched.
    fn is_full(&self) -> bool {
        self.tracks.len() >= self.keys_max
    }

    /// The open alerts, by key.
    #[must_use]
    pub fn open(&self) -> Vec<Alert> {
        self.tracks
            .values()
            .filter_map(|track| track.open)
            .collect()
    }

    /// The events since the last call, in order.
    pub fn take_events(&mut self) -> Vec<AlertEvent> {
        std::mem::take(&mut self.events)
    }
}

/// One reading of a watched level: the event it causes, if any.
fn step(
    track: &mut Track,
    now: TimeMs,
    (key, level): (AlertKey, u64),
    (gauge, quiet): (Gauge, DurationMs),
) -> Option<AlertEvent> {
    let Some(alert) = track.open else {
        let alert = Alert {
            key,
            raised_at: now,
            level,
            threshold: gauge.raise,
        };
        track.open = Some(alert);
        track.calm_since = None;
        return Some(AlertEvent::Raised(alert));
    };
    if !gauge.is_calm(level) {
        track.calm_since = None;
        return None;
    }
    let since = *track.calm_since.get_or_insert(now);
    if now.since(since) < quiet {
        return None;
    }
    track.open = None;
    track.calm_since = None;
    Some(AlertEvent::Cleared { alert, at: now })
}
