//! The share lock on a local folder: exclusive create, renewal, a lock left by a power cut
//! taken over, two engines racing for a free and for a stale lock (exactly one wins), hosts
//! whose clocks disagree by hours (staleness is judged by the share's clock alone), and a lock
//! lost or gone stale refused at the confirmation before a switch.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    clippy::print_stderr,
    clippy::excessive_nesting,
    missing_docs,
    unused_results
)]

mod support;

use std::fs::{self, File};
use std::sync::{Arc, Barrier};
use std::time::{Duration, SystemTime};

use smriti_engine::SystemHostClock;
use smriti_views::{Holder, LOCK_FILE, LockError, LockOutcome, LockOwner, LockTiming, ShareLock};
use support::{HandClock, fresh_folder};

const HOUR_MS: u64 = 3_600_000;
/// A moment in 2027, as a host's wall clock would say.
const START_MS: u64 = 1_800_000_000_000;

fn owner(host: &str, run: &str) -> LockOwner {
    LockOwner {
        host: host.to_owned(),
        run: run.to_owned(),
    }
}

fn lock_at(folder: &std::path::Path, host: &str, run: &str, clock_ms: u64) -> ShareLock {
    let clock = HandClock::at(clock_ms);
    ShareLock::new(
        folder,
        owner(host, run),
        LockTiming::default(),
        Box::new(clock),
    )
    .unwrap()
}

/// Sets the lock file's time `ago` before now, as if its holder stopped renewing then.
fn age_lock(folder: &std::path::Path, ago: Duration) {
    let file = File::options()
        .write(true)
        .open(folder.join(LOCK_FILE))
        .unwrap();
    file.set_modified(SystemTime::now() - ago).unwrap();
}

// covers: REQ-LOCK-001
#[test]
fn the_lock_is_created_once_and_names_its_holder() {
    let folder = fresh_folder("lock-create");
    let mut first = lock_at(&folder, "host-a", "run-1", START_MS);
    let mut second = lock_at(&folder, "host-b", "run-2", START_MS);
    assert_eq!(first.acquire().unwrap(), LockOutcome::Held);
    let text = fs::read_to_string(folder.join(LOCK_FILE)).unwrap();
    assert!(
        text.contains("host host-a") && text.contains("run run-1"),
        "{text}"
    );
    match second.acquire().unwrap() {
        LockOutcome::HeldByOther { host, age } => {
            assert_eq!(host.as_deref(), Some("host-a"));
            assert!(age < Duration::from_secs(60));
        }
        other => panic!("{other:?}"),
    }
    // The same run taking it again finds it its own.
    assert_eq!(first.acquire().unwrap(), LockOutcome::Held);
    first.release().unwrap();
    assert_eq!(second.acquire().unwrap(), LockOutcome::Held);
    let bad = ShareLock::new(
        &folder,
        owner("two words", "r"),
        LockTiming::default(),
        Box::new(SystemHostClock::new()),
    );
    assert!(matches!(bad, Err(LockError::BadOwner)));
}

// covers: REQ-LOCK-002
#[test]
fn renewal_rewrites_the_lock_on_its_period() {
    let folder = fresh_folder("lock-renew");
    let clock = HandClock::at(START_MS);
    let timing = LockTiming::default();
    let mut lock = ShareLock::new(
        &folder,
        owner("host-a", "run-1"),
        timing,
        Box::new(clock.clone()),
    )
    .unwrap();
    lock.acquire().unwrap();
    assert!(!lock.renew_if_due().unwrap());
    clock.advance(10_000);
    assert!(lock.renew_if_due().unwrap());
    let text = fs::read_to_string(folder.join(LOCK_FILE)).unwrap();
    assert!(text.contains("renewed 1"), "{text}");
    // A local clock that went back renews at once rather than never.
    clock.set(START_MS - HOUR_MS);
    assert!(lock.renew_if_due().unwrap());
}

// covers: REQ-LOCK-003
#[test]
fn a_lock_left_by_a_power_cut_is_taken_over_when_stale() {
    let folder = fresh_folder("lock-power");
    let mut gone = lock_at(&folder, "host-a", "run-1", START_MS);
    gone.acquire().unwrap();
    drop(gone); // The power is cut: the lock stays on the share.
    let mut next = lock_at(&folder, "host-b", "run-2", START_MS);
    assert!(matches!(
        next.acquire().unwrap(),
        LockOutcome::HeldByOther { .. }
    ));
    age_lock(&folder, Duration::from_secs(61));
    match next.acquire().unwrap() {
        LockOutcome::TakenOverStale {
            previous: Holder::Known(previous),
        } => assert_eq!(
            (previous.host.as_str(), previous.run.as_str()),
            ("host-a", "run-1")
        ),
        other => panic!("{other:?}"),
    }
    // A lock torn by the cut (an empty file) is taken over the same way.
    fs::write(folder.join(LOCK_FILE), b"").unwrap();
    age_lock(&folder, Duration::from_secs(120));
    let mut third = lock_at(&folder, "host-c", "run-3", START_MS);
    assert_eq!(
        third.acquire().unwrap(),
        LockOutcome::TakenOverStale {
            previous: Holder::Unreadable
        }
    );
    // The holder whose lock was taken finds it lost at its next confirmation.
    assert!(matches!(next.confirm(), Err(LockError::Lost { .. })));
}

/// Runs `rounds` rounds of `racers` locks taking the lock at once; each round's winners.
fn race(label: &str, racers: usize, rounds: usize, stale_first: bool) -> Vec<usize> {
    let folder = fresh_folder(label);
    let mut winners_per_round = Vec::new();
    for round in 0..rounds {
        if stale_first {
            let mut left = lock_at(&folder, "host-gone", &format!("gone-{round}"), START_MS);
            left.acquire().unwrap();
            age_lock(&folder, Duration::from_secs(3_600));
        }
        let barrier = Arc::new(Barrier::new(racers));
        let handles: Vec<_> = (0..racers)
            .map(|n| {
                let barrier = Arc::clone(&barrier);
                let folder = folder.clone();
                std::thread::spawn(move || {
                    let run = format!("run-{round}-{n}");
                    let mut lock = lock_at(&folder, &format!("host-{n}"), &run, START_MS);
                    barrier.wait();
                    let outcome = lock.acquire();
                    (lock, outcome)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let mut winners = 0;
        for (mut lock, outcome) in results {
            match outcome {
                Ok(LockOutcome::Held | LockOutcome::TakenOverStale { .. }) => {
                    winners += 1;
                    lock.release().unwrap();
                }
                Ok(LockOutcome::HeldByOther { .. }) | Err(LockError::Contended) => {}
                Err(error) => panic!("round {round}: {error}"),
            }
        }
        let _removed = fs::remove_file(folder.join(LOCK_FILE));
        winners_per_round.push(winners);
    }
    winners_per_round
}

// covers: REQ-LOCK-004
#[test]
fn two_engines_racing_for_a_free_lock_never_both_hold_it() {
    let winners = race("lock-race-free", 2, 200, false);
    assert!(winners.iter().all(|count| *count == 1), "{winners:?}");
}

// covers: REQ-LOCK-004, REQ-LOCK-003
#[test]
fn engines_racing_to_take_over_a_stale_lock_never_both_win() {
    let winners = race("lock-race-stale", 4, 200, true);
    assert!(winners.iter().all(|count| *count <= 1), "{winners:?}");
    assert!(
        winners.iter().filter(|count| **count == 1).count() > 150,
        "{winners:?}"
    );
}

// covers: REQ-LOCK-005
#[test]
fn clocks_of_hosts_hours_apart_never_decide_staleness() {
    let folder = fresh_folder("lock-skew");
    // A holder whose clock is two hours behind writes a fresh lock.
    let mut behind = lock_at(&folder, "host-behind", "run-1", START_MS - 2 * HOUR_MS);
    behind.acquire().unwrap();
    // A host whose clock is two hours ahead sees it fresh: the share's clock says so.
    let mut ahead = lock_at(&folder, "host-ahead", "run-2", START_MS + 2 * HOUR_MS);
    match ahead.acquire().unwrap() {
        LockOutcome::HeldByOther { host, age } => {
            assert_eq!(host.as_deref(), Some("host-behind"));
            assert!(age < Duration::from_secs(60), "{age:?}");
        }
        other => panic!("{other:?}"),
    }
    // When the holder truly stops renewing, a host whose clock is hours behind still takes
    // it over: the share's clock says it is stale.
    age_lock(&folder, Duration::from_secs(90));
    let mut far_behind = lock_at(&folder, "host-far", "run-3", START_MS - 9 * HOUR_MS);
    assert!(matches!(
        far_behind.acquire().unwrap(),
        LockOutcome::TakenOverStale { .. }
    ));
}

// covers: REQ-LOCK-006
#[test]
fn a_lock_gone_stale_or_lost_is_refused_at_confirmation() {
    let folder = fresh_folder("lock-confirm");
    let mut lock = lock_at(&folder, "host-a", "run-1", START_MS);
    assert!(matches!(lock.confirm(), Err(LockError::NotHeld)));
    lock.acquire().unwrap();
    lock.confirm().unwrap();
    age_lock(&folder, Duration::from_secs(61));
    assert!(matches!(lock.confirm(), Err(LockError::Stale { .. })));
    fs::remove_file(folder.join(LOCK_FILE)).unwrap();
    assert!(matches!(lock.confirm(), Err(LockError::Lost { now: None })));
}
