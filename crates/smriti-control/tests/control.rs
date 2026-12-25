//! The controller on a manual clock: pause, resume and cancel; the bandwidth cap; time windows;
//! the health gate; the starvation bound with the cap on; typed refusals.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::float_arithmetic,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results
)]

mod support;

use std::collections::BTreeMap;

use smriti_control::*;
use smriti_core::{DurationMs, TimeMs};
use support::*;

// covers: REQ-CONTROL-001, REQ-CONTROL-002
#[test]
fn a_pause_stops_new_tickets_and_resume_continues_where_it_stood() {
    let mut now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let adopt = control
        .open_job(now, JobSpec::new(JobKind::Adopt, 6, 600))
        .unwrap();
    let repair = control
        .open_job(now, JobSpec::new(JobKind::RepairSweep, 2, 0))
        .unwrap();
    for item in 0..6 {
        control.submit(now, ticket(adopt, item, 100)).unwrap();
    }
    for item in 0..2 {
        control.submit(now, ticket(repair, item, 0)).unwrap();
    }
    // One adopt ticket runs for a second, then the job is paused.
    let Next::Run(first) = control.next(now) else {
        panic!()
    };
    assert_eq!(first.job, adopt);
    now.0 += SECOND;
    control.finished(now, first, Outcome::Done).unwrap();
    control.pause(now, Target::Job(adopt)).unwrap();
    let started = drive(&mut control, &mut now, SECOND, TimeMs(DAY));
    assert!(started.iter().all(|start| start.ticket.job == repair));
    assert_eq!(started.len(), 2);
    let view = control.job(adopt).unwrap();
    assert_eq!(
        (view.state, view.progress.done_items, view.queued),
        (JobState::Paused, 1, 5)
    );
    assert_eq!(view.eta, Eta::Stopped);
    // Everything paused: nothing starts and no wait ends by itself.
    control.resume(now, Target::Job(adopt)).unwrap();
    control.pause(now, Target::All).unwrap();
    assert_eq!(control.next(now), Next::Wait { until: None });
    assert_eq!(control.bound(Class::New).held, Some(Hold::PausedAll));
    now.0 += HOUR;
    control.resume(now, Target::All).unwrap();
    // The paused hour does not count in the rate: one ticket of 100 bytes in one second.
    let view = control.job(adopt).unwrap();
    assert_eq!(view.progress.active_ms, SECOND);
    assert_eq!(view.eta, Eta::In(5 * SECOND));
    let started = drive(&mut control, &mut now, SECOND, TimeMs(2 * DAY));
    assert_eq!(started.len(), 5);
    let view = control.job(adopt).unwrap();
    assert_eq!(
        (view.state, view.progress.done_bytes),
        (JobState::Finished, 600)
    );
    assert_eq!(view.eta, Eta::Over);
    // A class pause holds every job of the class.
    let check = control
        .open_job(now, JobSpec::new(JobKind::CheckSweep, 1, 0))
        .unwrap();
    control.submit(now, ticket(check, 0, 0)).unwrap();
    control.pause(now, Target::Class(Class::Check)).unwrap();
    assert_eq!(control.next(now), Next::Wait { until: None });
    control.resume(now, Target::Class(Class::Check)).unwrap();
    assert!(matches!(control.next(now), Next::Run(_)));
}

// covers: REQ-CONTROL-003
#[test]
fn cancel_hands_back_queued_tickets_and_lets_running_ones_finish() {
    let now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let job = control
        .open_job(now, JobSpec::new(JobKind::FetchBack, 10, 1_000))
        .unwrap();
    let other = control
        .open_job(now, JobSpec::new(JobKind::FetchBack, 1, 0))
        .unwrap();
    for item in 0..10 {
        control.submit(now, ticket(job, item, 100)).unwrap();
    }
    control.submit(now, ticket(other, 0, 0)).unwrap();
    let mut running = Vec::new();
    for _ in 0..3 {
        let Next::Run(started) = control.next(now) else {
            panic!()
        };
        running.push(started);
    }
    control
        .finished(now, running.remove(0), Outcome::Done)
        .unwrap();
    control
        .finished(now, running.remove(0), Outcome::Failed)
        .unwrap();
    let dropped = control.cancel(now, job).unwrap();
    assert_eq!(dropped.len(), 7);
    assert_eq!(control.job(job).unwrap().state, JobState::Cancelling);
    // Nothing of the cancelled job starts; the other job's ticket does.
    let Next::Run(next) = control.next(now) else {
        panic!()
    };
    assert_eq!(next.job, other);
    assert_eq!(control.next(now), Next::Idle);
    assert!(matches!(
        control.submit(now, ticket(job, 99, 1)),
        Err(ControlError::JobOver { .. })
    ));
    // The running ticket finishes and counts: what finished is kept.
    control
        .finished(now, running.remove(0), Outcome::Done)
        .unwrap();
    let view = control.job(job).unwrap();
    assert_eq!(view.state, JobState::Cancelled);
    assert_eq!(
        (view.progress.done_items, view.progress.failed_items),
        (2, 1)
    );
    assert_eq!((view.queued, view.running), (0, 0));
    assert!(control.running().iter().all(|ticket| ticket.job != job));
}

// covers: REQ-CONTROL-006
#[test]
fn the_bandwidth_cap_holds_within_five_percent() {
    for (ticket_bytes, burst) in [(30_000, 50_000), (120_000, 50_000), (1_000, 5_000)] {
        let rate = 2_000_000;
        let mut config = small_config();
        config.cap = Some(Cap {
            bytes_per_second: rate,
            burst_bytes: burst,
        });
        let mut now = TimeMs(0);
        let mut control = Control::new(config, now).unwrap();
        let job = control
            .open_job(now, JobSpec::new(JobKind::Sync, 0, 0))
            .unwrap();
        let span = 60 * SECOND;
        let mut item = 0;
        let mut moved = 0_u64;
        while now.0 < span {
            while control.submit(now, ticket(job, item, ticket_bytes)).is_ok() {
                item += 1;
            }
            match control.next(now) {
                Next::Run(started) => {
                    moved += started.bytes;
                    let allowed = burst.max(ticket_bytes) + rate * now.0 / SECOND;
                    assert!(moved <= allowed, "{moved} > {allowed} at {now:?}");
                    control.finished(now, started, Outcome::Done).unwrap();
                }
                Next::Wait { until: Some(at) } => now = at,
                other => panic!("{other:?}"),
            }
        }
        let measured = moved as f64 / (now.0 as f64 / SECOND as f64);
        let ratio = measured / rate as f64;
        assert!(
            (0.95..=1.05).contains(&ratio),
            "ratio {ratio} for {ticket_bytes}"
        );
    }
}

// covers: REQ-CONTROL-006
#[test]
fn a_place_cap_slows_only_that_place() {
    let mut config = small_config();
    let slow = place(1);
    config.place_caps = vec![(
        slow,
        Cap {
            bytes_per_second: 100_000,
            burst_bytes: 10_000,
        },
    )];
    let mut now = TimeMs(0);
    let mut control = Control::new(config, now).unwrap();
    let job = control
        .open_job(now, JobSpec::new(JobKind::Adopt, 40, 400_000))
        .unwrap();
    for item in 0..40 {
        let at = if item % 2 == 0 {
            Some(slow)
        } else {
            Some(place(2))
        };
        let one = Ticket {
            place: at,
            ..ticket(job, item, 10_000)
        };
        control.submit(now, one).unwrap();
    }
    let started = drive(&mut control, &mut now, 0, TimeMs(DAY));
    assert_eq!(started.len(), 40);
    // 20 tickets of 10 kB at 100 kB/s after a 10 kB burst: about 1.9 s.
    assert!((1_850..=1_950).contains(&now.0), "{now:?}");
    assert_eq!(control.job(job).unwrap().state, JobState::Finished);
}

// covers: REQ-CONTROL-007
#[test]
fn windows_open_and_close_in_local_time() {
    let mut config = small_config();
    let night = place(7);
    config.offset = LocalOffset { minutes: 60 };
    config.windows = vec![
        WindowRule {
            scope: Scope::Class(Class::Check),
            windows: vec![DayWindow::hours((1, 0), (5, 0))],
        },
        WindowRule {
            scope: Scope::Place(night),
            windows: vec![DayWindow::hours((22, 0), (23, 0))],
        },
    ];
    config.queue_slots = 200;
    let mut now = TimeMs(0);
    let mut control = Control::new(config, now).unwrap();
    let check = control
        .open_job(now, JobSpec::new(JobKind::CheckSweep, 60, 0))
        .unwrap();
    let adopt = control
        .open_job(now, JobSpec::new(JobKind::Adopt, 3, 0))
        .unwrap();
    for item in 0..60 {
        control.submit(now, ticket(check, item, 0)).unwrap();
    }
    for item in 0..3 {
        let at_night = Ticket {
            place: Some(night),
            ..ticket(adopt, item, 0)
        };
        control.submit(now, at_night).unwrap();
    }
    // Each check takes 10 minutes: 24 fit in one four-hour window.
    let started = drive(&mut control, &mut now, 10 * MINUTE, TimeMs(3 * DAY));
    let local = |at: TimeMs| (at.0 + HOUR) % DAY;
    let checks: Vec<&Started> = started.iter().filter(|s| s.class == Class::Check).collect();
    assert_eq!(checks.len(), 60);
    assert!(
        checks
            .iter()
            .all(|s| (HOUR..5 * HOUR).contains(&local(s.at)))
    );
    assert_eq!(checks.iter().filter(|s| s.at.0 < DAY).count(), 24);
    assert_eq!(
        checks[24].at,
        TimeMs(DAY),
        "the second night opens at 01:00 local"
    );
    let nights: Vec<&Started> = started.iter().filter(|s| s.class == Class::New).collect();
    assert_eq!(nights.len(), 3);
    assert!(
        nights
            .iter()
            .all(|s| (22 * HOUR..23 * HOUR).contains(&local(s.at)))
    );
    assert_eq!(nights[0].at, TimeMs(21 * HOUR));
}

// covers: REQ-CONTROL-008
#[test]
fn a_failing_gate_holds_only_its_classes() {
    let mut now = TimeMs(0);
    let mut control = Control::new(small_config(), now).unwrap();
    let probe = Scripted::new();
    control.add_gate(
        now,
        GateSpec {
            classes: ClassSet::of(&[Class::Check, Class::Sync]),
            every: DurationMs(MINUTE),
            probe: Box::new(probe.clone()),
        },
    );
    let kinds = [
        JobKind::Adopt,
        JobKind::RepairSweep,
        JobKind::CheckSweep,
        JobKind::Sync,
    ];
    let jobs: Vec<JobId> = kinds
        .iter()
        .map(|kind| control.open_job(now, JobSpec::new(*kind, 3, 0)).unwrap())
        .collect();
    for job in &jobs {
        for item in 0..3 {
            control.submit(now, ticket(*job, item, 0)).unwrap();
        }
    }
    probe.health.set(Health::Failing(GateReason::LowSpace));
    let started = drive(&mut control, &mut now, SECOND, TimeMs(30 * SECOND));
    let counts = by_class(&started);
    assert_eq!(counts.get(&Class::New), Some(&3));
    assert_eq!(counts.get(&Class::Repair), Some(&3));
    assert_eq!(counts.get(&Class::Check), None);
    assert_eq!(counts.get(&Class::Sync), None);
    assert_eq!(
        control.bound(Class::Check).held,
        Some(Hold::Gate(GateReason::LowSpace))
    );
    assert_eq!(control.bound(Class::New).held, None);
    // Held classes wait for the gate's next question, not for ever.
    assert_eq!(
        control.next(now),
        Next::Wait {
            until: Some(TimeMs(MINUTE))
        }
    );
    let view = control.gates()[0];
    assert_eq!(view.health, Health::Failing(GateReason::LowSpace));
    probe.health.set(Health::Sound);
    let started = drive(&mut control, &mut now, SECOND, TimeMs(DAY));
    assert_eq!(started.len(), 6);
    assert_eq!(started[0].at, TimeMs(MINUTE));
    assert!(
        control
            .jobs()
            .iter()
            .all(|job| job.state == JobState::Finished)
    );
}

// covers: REQ-CONTROL-004, REQ-CONTROL-005
#[test]
fn the_starvation_bound_holds_with_the_cap_on() {
    let mut config = small_config();
    config.queue_slots = 16;
    config.ticket_bytes_max = 100_000;
    config.cap = Some(Cap {
        bytes_per_second: 1_000_000,
        burst_bytes: 64_000,
    });
    let mut now = TimeMs(0);
    let mut control = Control::new(config, now).unwrap();
    let jobs: BTreeMap<Class, JobId> = JobKind::ALL
        .iter()
        .map(|kind| {
            let id = control.open_job(now, JobSpec::new(*kind, 0, 0)).unwrap();
            (kind.default_class(), id)
        })
        .collect();
    let mut sizes = Lcg(7);
    let mut submitted: BTreeMap<(JobId, u64), TimeMs> = BTreeMap::new();
    let mut item = 0_u64;
    let mut served: BTreeMap<Class, u64> = BTreeMap::new();
    let mut worst: BTreeMap<Class, u64> = BTreeMap::new();
    let mut steps = 0;
    while now.0 < 600 * SECOND {
        steps += 1;
        assert!(steps < 1_000_000, "the clock stopped at {now:?}");
        // New work is kept full; every other class gets a ticket now and then.
        for (class, job) in &jobs {
            let wanted = *class == Class::New || sizes.below(8) == 0;
            let bytes = 1 + sizes.below(100_000);
            if wanted && control.submit(now, ticket(*job, item, bytes)).is_ok() {
                submitted.insert((*job, item), now);
                item += 1;
            }
        }
        match control.next(now) {
            Next::Run(started) => {
                let class = control.job(started.job).unwrap().class;
                let since = submitted.remove(&(started.job, started.item)).unwrap();
                let waited = now.0 - since.0;
                let most = worst.entry(class).or_default();
                *most = (*most).max(waited);
                *served.entry(class).or_default() += 1;
                control.finished(now, started, Outcome::Done).unwrap();
            }
            Next::Wait { until: Some(at) } => now = at,
            other => panic!("{other:?}"),
        }
    }
    for bound in control.bounds() {
        let class = bound.class;
        let limit = bound.bound_ms.unwrap();
        let waited = worst.get(&class).copied().unwrap_or(0);
        assert!(
            served.get(&class).copied().unwrap_or(0) > 10,
            "{class:?} hardly served"
        );
        assert!(waited <= limit, "{class:?} waited {waited} > {limit}");
        assert!(bound.waited_turns_max <= bound.turns, "{bound:?}");
        assert_eq!(bound.waited_ms_max, waited);
        assert_eq!(bound.held, None);
    }
    let check = control.bound(Class::Check);
    assert_eq!((check.turns, check.cap_ms_per_turn), (160, Some(100)));
}

// covers: REQ-CONTROL-011
#[test]
fn refusals_are_typed_and_change_nothing() {
    let now = TimeMs(0);
    let mut config = small_config();
    config.shares[3] = 0;
    assert_eq!(
        Control::new(config, now).err(),
        Some(ControlError::Config(ConfigProblem::ZeroShare(Class::Check)))
    );
    let mut config = small_config();
    config.queue_slots = 1;
    config.jobs_max = 1;
    let mut control = Control::new(config, now).unwrap();
    let job = control
        .open_job(now, JobSpec::new(JobKind::Adopt, 2, 0))
        .unwrap();
    assert_eq!(
        control.open_job(now, JobSpec::new(JobKind::Adopt, 1, 0)),
        Err(ControlError::JobTableFull)
    );
    assert_eq!(
        control.submit(now, ticket(JobId(9), 0, 0)),
        Err(ControlError::UnknownJob(JobId(9)))
    );
    assert_eq!(
        control.submit(now, ticket(job, 0, 2_000_000)),
        Err(ControlError::TicketTooLarge {
            bytes: 2_000_000,
            max: 1_000_000
        })
    );
    control.submit(now, ticket(job, 0, 0)).unwrap();
    assert_eq!(
        control.submit(now, ticket(job, 0, 0)),
        Err(ControlError::DuplicateTicket)
    );
    assert_eq!(
        control.submit(now, ticket(job, 1, 0)),
        Err(ControlError::QueueFull(Class::New))
    );
    assert_eq!(
        control.finished(now, ticket(job, 0, 0), Outcome::Done),
        Err(ControlError::NotRunning)
    );
    assert_eq!(control.job(job).unwrap().queued, 1);
}
