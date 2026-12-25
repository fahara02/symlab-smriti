//! Alerts and run-time settings on a manual clock: each alert kind raised once and cleared
//! once, hysteresis against flapping, the sink hook, and settings (a window, an alert
//! threshold) changed mid-run with their effect and their replay from the control log.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results
)]

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use smriti_control::alerts::{AlertEvent, AlertKind, AlertSink, Subject};
use smriti_control::telemetry::space::Space;
use smriti_control::telemetry::{Telemetry, TelemetryConfig};
use smriti_control::*;
use smriti_core::{TimeMs, WishFailure};
use support::*;

/// The kinds raised and cleared in a list of events.
fn kinds(events: &[AlertEvent]) -> Vec<(bool, AlertKind)> {
    events
        .iter()
        .map(|event| match event {
            AlertEvent::Raised(alert) => (true, alert.key.kind),
            AlertEvent::Cleared { alert, .. } => (false, alert.key.kind),
        })
        .collect()
}

/// A change by a test person.
fn change(key: SettingKey, value: SettingValue) -> Change {
    Change {
        key,
        value,
        who: "test person".to_owned(),
        why: "mid-run change".to_owned(),
    }
}

// covers: REQ-ALERT-001
#[test]
fn archive_alerts_raise_once_and_clear_once_after_the_quiet_time() {
    let mut now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let job = control
        .open_job(now, JobSpec::new(JobKind::Adopt, 1, 0))
        .unwrap();
    control.submit(now, ticket(job, 0, 0)).unwrap();
    control.pause(now, Target::All).unwrap();
    // A copy waits: raised at 24 h, once.
    for _ in 0..30 {
        now.0 += HOUR;
        let levels = ArchiveLevels {
            oldest_wait_ms: control.oldest_wait_ms(now),
            overdue_checks: 3,
            below_target: 2,
            intake_refused: 1,
        };
        control.watch_archive(now, &levels);
    }
    let events = control.take_alert_events();
    assert_eq!(
        kinds(&events),
        [
            (true, AlertKind::CheckOverdue),
            (true, AlertKind::BelowTarget),
            (true, AlertKind::IntakeRefused),
            (true, AlertKind::CopyWaiting),
        ]
    );
    let waiting = control
        .alerts()
        .into_iter()
        .find(|a| a.key.kind == AlertKind::CopyWaiting);
    assert_eq!(waiting.unwrap().raised_at, TimeMs(24 * HOUR));
    // Everything calm: cleared only after ten quiet minutes, once each.
    control.resume(now, Target::All).unwrap();
    let until = TimeMs(now.0 + 1);
    drive(&mut control, &mut now, 0, until);
    let calm = ArchiveLevels::default();
    for _ in 0..3 {
        control.watch_archive(now, &calm);
        now.0 += 5 * MINUTE;
    }
    let events = control.take_alert_events();
    assert_eq!(events.len(), 4);
    assert!(
        events
            .iter()
            .all(|e| matches!(e, AlertEvent::Cleared { at, .. } if at.0 == now.0 - 5 * MINUTE))
    );
    assert!(control.alerts().is_empty());
}

// covers: REQ-ALERT-002
#[test]
fn a_level_wavering_near_the_threshold_does_not_flap() {
    let mut now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let disk = place(1);
    let at = |used| PlaceLevels {
        used_percent: Some(used),
        ..PlaceLevels::default()
    };
    // Raise at 80 %, clear below 75 % after ten quiet minutes.
    for used in [70, 81, 78, 82, 76, 79, 74, 74, 79, 74, 74, 74, 74] {
        control.watch_place(now, disk, &at(used));
        now.0 += 4 * MINUTE;
    }
    let events = control.take_alert_events();
    assert_eq!(
        kinds(&events),
        [
            (true, AlertKind::PlaceFilling),
            (false, AlertKind::PlaceFilling)
        ]
    );
    match events[1] {
        AlertEvent::Cleared { alert, at } => {
            assert_eq!(alert.key.subject, Subject::Place(disk));
            assert_eq!(
                (alert.raised_at, at),
                (TimeMs(4 * MINUTE), TimeMs(48 * MINUTE))
            );
        }
        other => panic!("{other:?}"),
    }
}

// covers: REQ-ALERT-003
#[test]
fn place_alerts_come_from_the_telemetry_and_the_time_away() {
    let mut now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let mut telemetry = Telemetry::new(TelemetryConfig::default()).unwrap();
    let (disk, gb) = (place(2), 1_000_000_000_u64);
    // Ten days of 5 GB a day on a 100 GB disk, and errors at the end.
    for day in 0..=10 {
        let used = 10 * gb + day * 5 * gb;
        let space = Space {
            total: 100 * gb,
            free: 100 * gb - used,
            available: 100 * gb - used,
        };
        telemetry.record(now, disk, Ok(space)).unwrap();
        if day < 10 {
            now.0 += DAY;
        }
    }
    for _ in 0..5 {
        telemetry.note_failure(now, disk, WishFailure::Io).unwrap();
    }
    let levels = control.place_levels(&telemetry, (now, disk), 2 * DAY);
    assert_eq!(levels.used_percent, Some(60));
    assert_eq!(levels.full_in_days, Some(8));
    assert_eq!(levels.errors_in_window, 5);
    control.watch_place(now, disk, &levels);
    let events = control.take_alert_events();
    assert_eq!(
        kinds(&events),
        [
            (true, AlertKind::PlaceAway),
            (true, AlertKind::PlaceFullSoon),
            (true, AlertKind::RepeatedErrors),
        ]
    );
    // An hour later the errors left the window, the place came back: those clear after the
    // quiet time; the forecast still says full soon.
    now.0 += HOUR + MINUTE;
    for _ in 0..3 {
        let levels = control.place_levels(&telemetry, (now, disk), 0);
        control.watch_place(now, disk, &levels);
        now.0 += 6 * MINUTE;
    }
    let events = control.take_alert_events();
    assert_eq!(
        kinds(&events),
        [
            (false, AlertKind::PlaceAway),
            (false, AlertKind::RepeatedErrors)
        ]
    );
    let open: Vec<AlertKind> = control.alerts().iter().map(|a| a.key.kind).collect();
    assert_eq!(open, [AlertKind::PlaceFullSoon]);
}

/// A sink that keeps what it is given.
struct Keep(Rc<RefCell<Vec<AlertEvent>>>);

impl AlertSink for Keep {
    fn deliver(&mut self, event: &AlertEvent) {
        self.0.borrow_mut().push(*event);
    }
}

// covers: REQ-ALERT-004
#[test]
fn a_sink_hears_every_event_in_order() {
    let now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let heard = Rc::new(RefCell::new(Vec::new()));
    control.set_alert_sink(Box::new(Keep(heard.clone())));
    let levels = ArchiveLevels {
        below_target: 1,
        ..ArchiveLevels::default()
    };
    control.watch_archive(now, &levels);
    control.watch_archive(now, &levels);
    assert_eq!(*heard.borrow(), control.take_alert_events());
    assert_eq!(heard.borrow().len(), 1);
}

// covers: REQ-SETTING-002, REQ-SETTING-003
#[test]
fn a_window_and_a_threshold_changed_mid_run_take_effect_and_replay() {
    let folder = scratch("live");
    let mut now = TimeMs(0);
    let (mut persisted, _) = Persisted::open(&folder, small_config(), now).unwrap();
    let job = persisted
        .apply(|c| {
            c.open_job(now, JobSpec::new(JobKind::CheckSweep, 0, 0))
                .unwrap()
        })
        .unwrap();
    for item in 0..40 {
        persisted
            .apply(|c| c.submit(now, ticket(job, item, 0)).unwrap())
            .unwrap();
    }
    // Ten checks run, an hour apart; then the window narrows to 01:00-03:00 mid-run.
    for _ in 0..10 {
        persisted
            .apply(|c| {
                let Next::Run(started) = c.next(now) else {
                    panic!()
                };
                c.finished(now, started, Outcome::Done).unwrap();
            })
            .unwrap();
        now.0 += HOUR;
    }
    let window = parse_value(SettingKey::Window(Class::Check), "01:00-03:00").unwrap();
    let key = SettingKey::Window(Class::Check);
    persisted
        .apply(|c| c.set(now, change(key, window)).unwrap())
        .unwrap();
    let next = persisted.apply(|c| c.next(now)).unwrap();
    assert_eq!(
        next,
        Next::Wait {
            until: Some(TimeMs(DAY + HOUR))
        }
    );
    // The alert threshold drops from 24 h to 1 h mid-run: a two-hour wait now raises.
    let threshold = SettingKey::from_name("alert.copy_wait_ms").unwrap();
    let hour = SettingValue::Number(i64::try_from(HOUR).unwrap());
    persisted
        .apply(|c| c.set(now, change(threshold, hour)).unwrap())
        .unwrap();
    let levels = ArchiveLevels {
        oldest_wait_ms: 2 * HOUR,
        ..ArchiveLevels::default()
    };
    persisted.apply(|c| c.watch_archive(now, &levels)).unwrap();
    assert_eq!(persisted.control().alerts().len(), 1);
    // Typed refusals change nothing.
    let refused = persisted
        .apply(|c| c.set(now, change(threshold, SettingValue::Number(1))))
        .unwrap();
    assert!(matches!(
        refused,
        Err(ControlError::Setting(SettingProblem::OutOfRange { .. }))
    ));
    let burst = change(SettingKey::CapBurstBytes, SettingValue::Number(10));
    let refused = persisted.apply(|c| c.set(now, burst)).unwrap();
    assert_eq!(refused, Err(ControlError::Setting(SettingProblem::CapOff)));
    let clear = SettingKey::from_name("alert.fill_percent_clear").unwrap();
    let refused = persisted.apply(|c| c.set(now, change(clear, SettingValue::Number(90))));
    assert!(matches!(
        refused.unwrap(),
        Err(ControlError::Setting(SettingProblem::ClearBeyondRaise(_)))
    ));
    // The replay gives the same settings and the same effect.
    drop(persisted);
    let (mut persisted, _) = Persisted::open(&folder, small_config(), now).unwrap();
    assert_eq!(persisted.control().get(key), window);
    assert_eq!(persisted.control().get(threshold), hour);
    for item in 10..40 {
        persisted
            .apply(|c| c.submit(now, ticket(job, item, 0)).unwrap())
            .unwrap();
    }
    let next = persisted.apply(|c| c.next(now)).unwrap();
    assert_eq!(
        next,
        Next::Wait {
            until: Some(TimeMs(DAY + HOUR))
        }
    );
    let log = std::fs::read_to_string(folder.join(CONTROL_LOG)).unwrap();
    assert!(log.contains(" set 36000000 window.check 01:00-03:00 test%20person mid-run%20change "));
}
