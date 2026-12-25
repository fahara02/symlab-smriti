//! Settings changed at run time, and the alerts the controller raises from the levels a host
//! brings. A change takes effect at the next call: a narrowed window holds the tickets of
//! running jobs at once, a new cap refills from full at the moment of the change.

use smriti_core::{DurationMs, PlaceId, TimeMs};

use crate::alerts::{Alert, AlertEvent, AlertKey, AlertKind, AlertSink, Gauge, Subject, Worse};
use crate::bucket::{Bucket, Cap};
use crate::config::ControlConfig;
use crate::control::Control;
use crate::error::ControlError;
use crate::record::ControlRecord;
use crate::rota::Rota;
use crate::settings::{Change, SettingKey, SettingProblem, SettingValue, in_range};
use crate::telemetry::Telemetry;
use crate::telemetry::growth::Forecast;
use crate::window::{LocalOffset, Scope, WindowRule};

/// Levels of the archive as a whole, brought by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveLevels {
    /// The longest a copy has waited to be written or repaired, in ms.
    pub oldest_wait_ms: u64,
    /// Copies past their place's check age.
    pub overdue_checks: u64,
    /// Objects below their copies target.
    pub below_target: u64,
    /// Offers refused for want of space since the last reading.
    pub intake_refused: u64,
}

/// Levels of one place, brought by the host or read from the telemetry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PlaceLevels {
    /// How long the place has been away, in ms; 0 when attached.
    pub away_ms: u64,
    /// Percent of its space used, if known.
    pub used_percent: Option<u64>,
    /// Days until full by the forecast, if one is given.
    pub full_in_days: Option<u64>,
    /// Errors within the alert window.
    pub errors_in_window: u64,
}

impl Control {
    /// The value of a setting now.
    #[must_use]
    pub fn get(&self, key: SettingKey) -> SettingValue {
        get_from(&self.config, key)
    }

    /// Changes a setting: checked, recorded with who and why, in effect from the next call.
    ///
    /// # Errors
    /// [`ControlError::Setting`]; nothing changed.
    pub fn set(&mut self, now: TimeMs, change: Change) -> Result<(), ControlError> {
        let now = self.moment(now);
        self.apply_setting(now, change.key, change.value)
            .map_err(ControlError::Setting)?;
        self.emit(ControlRecord::Set {
            at: now,
            key: change.key,
            value: change.value,
            who: change.who,
            why: change.why,
        });
        Ok(())
    }

    /// Applies a setting at `now` without recording it (also used by the replay).
    pub(crate) fn apply_setting(
        &mut self,
        now: TimeMs,
        key: SettingKey,
        value: SettingValue,
    ) -> Result<(), SettingProblem> {
        let mut config = self.config.clone();
        put(&mut config, key, value)?;
        config.check().map_err(SettingProblem::Config)?;
        config.alerts.check()?;
        let shares_changed = config.shares != self.config.shares;
        let cap_changed = config.cap != self.config.cap;
        self.config = config;
        if shares_changed {
            self.rota = Rota::new(self.config.shares);
        }
        if cap_changed {
            self.bucket = self.config.cap.map(|cap| Bucket::new(cap, now));
        }
        self.alerts.set_keys_max(self.config.alerts.keys_max);
        Ok(())
    }

    /// Sends alert events to `sink` as well as to [`Control::take_alert_events`].
    pub fn set_alert_sink(&mut self, sink: Box<dyn AlertSink>) {
        self.alerts.set_sink(sink);
    }

    /// The open alerts.
    #[must_use]
    pub fn alerts(&self) -> Vec<Alert> {
        self.alerts.open()
    }

    /// The alerts raised and cleared since the last call, in order.
    pub fn take_alert_events(&mut self) -> Vec<AlertEvent> {
        self.alerts.take_events()
    }

    /// The longest a queued ticket of new work or repair has waited at `now`, in ms.
    #[must_use]
    pub fn oldest_wait_ms(&self, now: TimeMs) -> u64 {
        let classes = [crate::class::Class::New, crate::class::Class::Repair];
        let queues = classes
            .iter()
            .filter_map(|class| self.queues.get(class.index()));
        let since = queues
            .filter_map(|queue| queue.front().map(|queued| queued.since))
            .min();
        since.map_or(0, |since| now.since(since).0)
    }

    /// Takes the levels of the archive and raises or clears its alerts.
    pub fn watch_archive(&mut self, now: TimeMs, levels: &ArchiveLevels) {
        let now = self.moment(now);
        let a = self.config.alerts;
        let quiet = DurationMs(a.quiet_ms);
        let readings = [
            (
                AlertKind::CopyWaiting,
                levels.oldest_wait_ms,
                a.copy_wait_ms,
            ),
            (
                AlertKind::CheckOverdue,
                levels.overdue_checks,
                a.check_overdue_copies,
            ),
            (
                AlertKind::BelowTarget,
                levels.below_target,
                a.below_target_objects,
            ),
            (
                AlertKind::IntakeRefused,
                levels.intake_refused,
                a.intake_refusals,
            ),
        ];
        for (kind, level, raise) in readings {
            let key = AlertKey {
                kind,
                subject: Subject::Archive,
            };
            self.alerts
                .observe(now, (key, level), (Gauge::at_least(raise), quiet));
        }
    }

    /// Takes the levels of a place and raises or clears its alerts.
    pub fn watch_place(&mut self, now: TimeMs, place: PlaceId, levels: &PlaceLevels) {
        let now = self.moment(now);
        let a = self.config.alerts;
        let quiet = DurationMs(a.quiet_ms);
        let (filling, soon) = place_gauges(&a);
        let readings = [
            (
                AlertKind::PlaceAway,
                levels.away_ms,
                Gauge::at_least(a.place_away_ms),
            ),
            (
                AlertKind::PlaceFilling,
                levels.used_percent.unwrap_or(0),
                filling,
            ),
            (
                AlertKind::PlaceFullSoon,
                levels.full_in_days.unwrap_or(u64::MAX),
                soon,
            ),
            (
                AlertKind::RepeatedErrors,
                levels.errors_in_window,
                Gauge::at_least(a.errors_raise),
            ),
        ];
        for (kind, level, gauge) in readings {
            let key = AlertKey {
                kind,
                subject: Subject::Place(place),
            };
            self.alerts.observe(now, (key, level), (gauge, quiet));
        }
    }

    /// The levels of a place as the telemetry shows them at `now`, with its time away.
    #[must_use]
    pub fn place_levels(
        &self,
        telemetry: &Telemetry,
        (now, place): (TimeMs, PlaceId),
        away_ms: u64,
    ) -> PlaceLevels {
        let report = telemetry.report(now, place);
        let used_percent = report
            .and_then(|r| r.space)
            .and_then(|(_, space)| space.used().saturating_mul(100).checked_div(space.total));
        let full_in_days = report.and_then(|r| match r.forecast {
            Forecast::FullIn { days, .. } => Some(days),
            Forecast::NotGrowing(_) | Forecast::Unknown(_) => None,
        });
        let since = now.before(DurationMs(self.config.alerts.error_window_ms));
        PlaceLevels {
            away_ms,
            used_percent,
            full_in_days,
            errors_in_window: telemetry.errors_since(place, since),
        }
    }
}

/// The gauges of a place's space: filling (higher is worse) and full soon (lower is worse).
fn place_gauges(a: &crate::settings::AlertSettings) -> (Gauge, Gauge) {
    let filling = Gauge {
        worse: Worse::Higher,
        raise: a.fill_percent_raise,
        clear: a.fill_percent_clear,
    };
    let soon = Gauge {
        worse: Worse::Lower,
        raise: a.full_in_days_raise,
        clear: a.full_in_days_clear,
    };
    (filling, soon)
}

/// The value of a setting in a config.
fn get_from(config: &ControlConfig, key: SettingKey) -> SettingValue {
    let number = |value: u64| SettingValue::Number(i64::try_from(value).unwrap_or(i64::MAX));
    match key {
        SettingKey::Share(class) => number(config.shares.get(class.index()).copied().unwrap_or(0)),
        SettingKey::QueueSlots => number(config.queue_slots),
        SettingKey::JobsMax => number(config.jobs_max),
        SettingKey::TicketBytesMax => number(config.ticket_bytes_max),
        SettingKey::CheckpointItems => number(config.checkpoint_items),
        SettingKey::CapBytesPerSecond => number(config.cap.map_or(0, |cap| cap.bytes_per_second)),
        SettingKey::CapBurstBytes => match config.cap {
            Some(cap) => number(cap.burst_bytes),
            None => key.info().default,
        },
        SettingKey::OffsetMinutes => SettingValue::Number(i64::from(config.offset.minutes)),
        SettingKey::Window(class) => SettingValue::Window(
            config
                .rule(Scope::Class(class))
                .and_then(|rule| rule.windows.first().copied()),
        ),
        SettingKey::Alert(index) => {
            number(config.alerts.numbers().get(index).copied().unwrap_or(0))
        }
    }
}

/// A number setting's value, checked against its range.
fn number_of(key: SettingKey, value: SettingValue) -> Result<u64, SettingProblem> {
    let SettingValue::Number(number) = value else {
        return Err(SettingProblem::WrongKind(key));
    };
    let number = in_range(key, number)?;
    u64::try_from(number).map_err(|_| SettingProblem::WrongKind(key))
}

/// Puts a value into a config.
fn put(
    config: &mut ControlConfig,
    key: SettingKey,
    value: SettingValue,
) -> Result<(), SettingProblem> {
    match key {
        SettingKey::Share(class) => {
            let share = number_of(key, value)?;
            if let Some(slot) = config.shares.get_mut(class.index()) {
                *slot = share;
            }
        }
        SettingKey::QueueSlots => config.queue_slots = number_of(key, value)?,
        SettingKey::JobsMax => config.jobs_max = number_of(key, value)?,
        SettingKey::TicketBytesMax => config.ticket_bytes_max = number_of(key, value)?,
        SettingKey::CheckpointItems => config.checkpoint_items = number_of(key, value)?,
        SettingKey::CapBytesPerSecond => put_rate(config, number_of(key, value)?),
        SettingKey::CapBurstBytes => put_burst(config, number_of(key, value)?)?,
        SettingKey::OffsetMinutes => put_offset(config, key, value)?,
        SettingKey::Window(class) => put_window(config, key, class, value)?,
        SettingKey::Alert(index) => config.alerts.set_number(index, number_of(key, value)?),
    }
    Ok(())
}

/// Sets the cap's rate; 0 turns the cap off.
fn put_rate(config: &mut ControlConfig, rate: u64) {
    let fallback = crate::settings::default_number(SettingKey::CapBurstBytes);
    let burst = config.cap.map_or(fallback, |cap| cap.burst_bytes);
    config.cap = (rate > 0).then_some(Cap {
        bytes_per_second: rate,
        burst_bytes: burst,
    });
}

/// Sets the cap's burst.
fn put_burst(config: &mut ControlConfig, burst: u64) -> Result<(), SettingProblem> {
    let cap = config.cap.as_mut().ok_or(SettingProblem::CapOff)?;
    cap.burst_bytes = burst;
    Ok(())
}

/// Sets the local offset.
fn put_offset(
    config: &mut ControlConfig,
    key: SettingKey,
    value: SettingValue,
) -> Result<(), SettingProblem> {
    let SettingValue::Number(number) = value else {
        return Err(SettingProblem::WrongKind(key));
    };
    let minutes = i32::try_from(in_range(key, number)?).map_err(|_| SettingProblem::BadText)?;
    config.offset = LocalOffset { minutes };
    Ok(())
}

/// Sets or clears the window of a class.
fn put_window(
    config: &mut ControlConfig,
    key: SettingKey,
    class: crate::class::Class,
    value: SettingValue,
) -> Result<(), SettingProblem> {
    let SettingValue::Window(window) = value else {
        return Err(SettingProblem::WrongKind(key));
    };
    config
        .windows
        .retain(|rule| rule.scope != Scope::Class(class));
    if let Some(window) = window {
        config.windows.push(WindowRule {
            scope: Scope::Class(class),
            windows: vec![window],
        });
    }
    Ok(())
}
