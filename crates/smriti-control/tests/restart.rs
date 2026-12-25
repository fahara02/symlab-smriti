//! Resumable after a power cut: the controller is rebuilt from its control log alone. A cancel
//! cut short by the power is completed, finished work is kept, pauses hold, a torn last line is
//! cut off, and damage or a gap in the log stops the opening with a typed error.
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

use std::fs::{self, OpenOptions};
use std::io::Write;

use smriti_control::*;
use smriti_core::TimeMs;
use support::*;

/// Starts tickets until `count` run, each finishing at once.
fn run_some(persisted: &mut Persisted, now: TimeMs, count: usize) {
    for _ in 0..count {
        persisted
            .apply(|control| {
                let Next::Run(started) = control.next(now) else {
                    panic!()
                };
                control.finished(now, started, Outcome::Done).unwrap();
            })
            .unwrap();
    }
}

// covers: REQ-CONTROL-003, REQ-CONTROL-010
#[test]
fn cancel_mid_job_then_a_power_cut_leaves_a_consistent_state() {
    let folder = scratch("cancel");
    let now = TimeMs(1_000);
    let (mut persisted, opened) = Persisted::open(&folder, small_config(), now).unwrap();
    assert_eq!(opened, LogOpened::default());
    let spec = |kind| JobSpec::new(kind, 5, 500);
    let [cancelled, paused, running] =
        [JobKind::Adopt, JobKind::RepairSweep, JobKind::Sync].map(|kind| {
            persisted
                .apply(|c| c.open_job(now, spec(kind)).unwrap())
                .unwrap()
        });
    for item in 0..5 {
        persisted
            .apply(|c| c.submit(now, ticket(cancelled, item, 100)).unwrap())
            .unwrap();
    }
    // Two adopt tickets finish, a third is running when the cancel comes.
    run_some(&mut persisted, now, 2);
    let third = persisted
        .apply(|c| match c.next(now) {
            Next::Run(started) => started,
            other => panic!("{other:?}"),
        })
        .unwrap();
    assert_eq!(third.job, cancelled);
    let dropped = persisted
        .apply(|c| c.cancel(now, cancelled).unwrap())
        .unwrap();
    assert_eq!(dropped.len(), 2);
    persisted
        .apply(|c| c.pause(now, Target::Job(paused)).unwrap())
        .unwrap();
    for item in 0..5 {
        persisted
            .apply(|c| c.submit(now, ticket(running, item, 100)).unwrap())
            .unwrap();
    }
    // The sync job gets two tickets done.
    run_some(&mut persisted, now, 2);
    let before = persisted.control().job(running).unwrap();
    assert_eq!(before.progress.done_items, 2);
    // The power goes while the third adopt ticket runs, in the middle of a line.
    drop(persisted);
    let log = folder.join(CONTROL_LOG);
    let mut file = OpenOptions::new().append(true).open(&log).unwrap();
    file.write_all(b"99 finished 1 #00").unwrap();
    drop(file);
    let later = TimeMs(50_000);
    let (mut persisted, opened) = Persisted::open(&folder, small_config(), later).unwrap();
    assert!(opened.torn_tail_cut);
    let control = persisted.control();
    let gone = control.job(cancelled).unwrap();
    assert_eq!(
        gone.state,
        JobState::Cancelled,
        "nothing runs after a restart"
    );
    assert_eq!(
        (gone.progress.done_items, gone.queued, gone.running),
        (2, 0, 0)
    );
    assert_eq!(control.job(paused).unwrap().state, JobState::Paused);
    let resumed = control.job(running).unwrap();
    assert_eq!(
        (resumed.state, resumed.progress.done_items),
        (JobState::Running, 2)
    );
    assert_eq!(resumed.progress.done_bytes, 200);
    assert_eq!(persisted.apply(|c| c.next(later)).unwrap(), Next::Idle);
    // The host gives the tickets not done again; the sync job finishes; the cancelled one
    // takes none.
    for item in 2..5 {
        persisted
            .apply(|c| c.submit(later, ticket(running, item, 100)).unwrap())
            .unwrap();
    }
    let refused = persisted
        .apply(|c| c.submit(later, ticket(cancelled, 9, 1)))
        .unwrap();
    assert!(matches!(refused, Err(ControlError::JobOver { .. })));
    run_some(&mut persisted, later, 3);
    assert_eq!(
        persisted.control().job(running).unwrap().state,
        JobState::Finished
    );
    assert_eq!(persisted.apply(|c| c.next(later)).unwrap(), Next::Idle);
    // A third opening sees the same jobs: the cancel completed at the second is in the log.
    drop(persisted);
    let (persisted, opened) = Persisted::open(&folder, small_config(), later).unwrap();
    assert!(!opened.torn_tail_cut);
    let states: Vec<JobState> = persisted.control().jobs().iter().map(|j| j.state).collect();
    assert_eq!(
        states,
        [JobState::Cancelled, JobState::Paused, JobState::Finished]
    );
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches(" cancelled 1 ").count(), 1);
}

// covers: REQ-CONTROL-010
#[test]
fn a_restart_keeps_pauses_and_a_host_recount_raises_progress() {
    let folder = scratch("pauses");
    let now = TimeMs(0);
    let mut config = small_config();
    config.checkpoint_items = 100;
    let (mut persisted, _) = Persisted::open(&folder, config.clone(), now).unwrap();
    let job = persisted
        .apply(|c| {
            c.open_job(now, JobSpec::new(JobKind::CheckSweep, 4, 0))
                .unwrap()
        })
        .unwrap();
    for item in 0..4 {
        persisted
            .apply(|c| c.submit(now, ticket(job, item, 0)).unwrap())
            .unwrap();
    }
    run_some(&mut persisted, now, 3);
    persisted
        .apply(|c| c.pause(now, Target::Class(Class::Sync)).unwrap())
        .unwrap();
    persisted
        .apply(|c| c.pause(now, Target::All).unwrap())
        .unwrap();
    drop(persisted);
    let (mut persisted, _) = Persisted::open(&folder, config, now).unwrap();
    let control = persisted.control();
    assert!(control.is_paused());
    assert!(control.paused_classes().contains(Class::Sync));
    // No checkpoint after three items (one every 100): the host recounts from its index.
    assert_eq!(control.job(job).unwrap().progress.done_items, 0);
    persisted
        .apply(|c| c.reconcile(now, job, (3, 0)).unwrap())
        .unwrap();
    persisted
        .apply(|c| c.reconcile(now, job, (1, 0)).unwrap())
        .unwrap();
    assert_eq!(persisted.control().job(job).unwrap().progress.done_items, 3);
    persisted
        .apply(|c| c.submit(now, ticket(job, 3, 0)).unwrap())
        .unwrap();
    let next = persisted.apply(|c| c.next(now)).unwrap();
    assert_eq!(next, Next::Wait { until: None });
    persisted
        .apply(|c| c.resume(now, Target::All).unwrap())
        .unwrap();
    run_some(&mut persisted, now, 1);
    assert_eq!(
        persisted.control().job(job).unwrap().state,
        JobState::Finished
    );
}

// covers: REQ-CONTROL-010
#[test]
fn damage_or_a_gap_in_the_log_stops_the_opening() {
    let folder = scratch("damage");
    let now = TimeMs(0);
    let (mut persisted, _) = Persisted::open(&folder, small_config(), now).unwrap();
    for kind in [JobKind::Adopt, JobKind::Sync] {
        persisted
            .apply(|c| c.open_job(now, JobSpec::new(kind, 1, 0)).unwrap())
            .unwrap();
    }
    drop(persisted);
    let log = folder.join(CONTROL_LOG);
    let good = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = good.lines().collect();
    assert_eq!(lines.len(), 4);
    let edited = good.replacen("adopt", "fetch-back", 1);
    fs::write(&log, edited).unwrap();
    match Persisted::open(&folder, small_config(), now) {
        Err(LogError::Control(ControlError::Log(LogProblem::Damaged { line: 1 }))) => {}
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("damage was not seen"),
    }
    let gap = format!("{}\n{}\n", lines[0], lines[2]);
    fs::write(&log, gap).unwrap();
    match Persisted::open(&folder, small_config(), now) {
        Err(LogError::Control(ControlError::Log(LogProblem::Gap {
            expected: 2,
            found: 3,
        }))) => {}
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("the gap was not seen"),
    }
}
