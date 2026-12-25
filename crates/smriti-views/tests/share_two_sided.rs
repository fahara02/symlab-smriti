//! The share lock on one Samba folder used at once from its own disk and through a CIFS mount
//! (vers=3.0). `SMRITI_SHARE_LOCAL` is the folder on the server's disk, `SMRITI_SHARE_CIFS` the
//! same folder mounted; without them the tests are not run. Short intervals: renewed every
//! second, stale after four.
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
#![cfg(unix)]

mod support;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};
use std::time::Duration;

use smriti_engine::SystemHostClock;
use smriti_views::{LockError, LockOutcome, LockOwner, LockTiming, ShareLock};
use support::fresh_folder_in;

const TIMING: LockTiming = LockTiming {
    renew_every: Duration::from_secs(1),
    stale_after: Duration::from_secs(4),
};

/// The same new folder seen from the disk and through the mount.
fn two_sides(label: &str) -> (PathBuf, PathBuf) {
    let local = PathBuf::from(std::env::var_os("SMRITI_SHARE_LOCAL").expect("SMRITI_SHARE_LOCAL"));
    let cifs = PathBuf::from(std::env::var_os("SMRITI_SHARE_CIFS").expect("SMRITI_SHARE_CIFS"));
    let folder = fresh_folder_in(&local, label);
    let name = folder.file_name().unwrap().to_owned();
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
    let through = cifs.join(name);
    for _ in 0..50 {
        if through.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    (folder, through)
}

fn lock(folder: &Path, host: &str, run: &str) -> ShareLock {
    let owner = LockOwner {
        host: host.to_owned(),
        run: run.to_owned(),
    };
    ShareLock::new(folder, owner, TIMING, Box::new(SystemHostClock::new())).unwrap()
}

fn wins(outcome: &Result<LockOutcome, LockError>) -> bool {
    matches!(
        outcome,
        Ok(LockOutcome::Held | LockOutcome::TakenOverStale { .. })
    )
}

// covers: REQ-LOCK-007
#[test]
#[ignore = "needs a Samba folder in SMRITI_SHARE_LOCAL mounted by CIFS at SMRITI_SHARE_CIFS"]
fn two_holders_from_both_sides_at_once_exactly_one_wins() {
    let (local, cifs) = two_sides("race");
    for round in 0..30 {
        let barrier = Arc::new(Barrier::new(2));
        let sides = [(local.clone(), "host-disk"), (cifs.clone(), "host-mount")];
        let handles: Vec<_> = sides
            .into_iter()
            .map(|(folder, host)| {
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    let mut held = lock(&folder, host, &format!("{host}-{round}"));
                    barrier.wait();
                    let outcome = held.acquire();
                    (held, outcome)
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let winners = results.iter().filter(|(_, outcome)| wins(outcome)).count();
        for (_, outcome) in &results {
            if let Err(error) = outcome {
                assert!(
                    matches!(error, LockError::Contended),
                    "round {round}: {error}"
                );
            }
        }
        assert_eq!(
            winners,
            1,
            "round {round}: {:?}",
            results.iter().map(|r| &r.1).collect::<Vec<_>>()
        );
        for (mut held, outcome) in results {
            if wins(&outcome) {
                held.release().unwrap();
            }
        }
    }
}

/// A holder on `from` is killed; the other side sees it held, then takes it over when stale,
/// while a live holder renewing is never taken over.
fn killed_and_taken_over(from: &Path, other: &Path, label: &str) {
    let mut live = lock(from, "host-live", &format!("{label}-live"));
    assert_eq!(live.acquire().unwrap(), LockOutcome::Held);
    let mut taker = lock(other, "host-taker", &format!("{label}-taker"));
    for _ in 0..6 {
        std::thread::sleep(Duration::from_secs(1));
        live.renew().unwrap();
        let outcome = taker.acquire().unwrap();
        assert!(
            matches!(outcome, LockOutcome::HeldByOther { .. }),
            "{outcome:?}"
        );
    }
    drop(live); // Killed: no release, no more renewals.
    std::thread::sleep(Duration::from_secs(5));
    let outcome = taker.acquire().unwrap();
    eprintln!("{label}: {outcome:?}");
    assert!(
        matches!(outcome, LockOutcome::TakenOverStale { .. }),
        "{outcome:?}"
    );
    taker.confirm().unwrap();
    taker.release().unwrap();
}

// covers: REQ-LOCK-007
#[test]
#[ignore = "needs a Samba folder in SMRITI_SHARE_LOCAL mounted by CIFS at SMRITI_SHARE_CIFS"]
fn a_killed_holder_is_taken_over_from_either_side() {
    let (local, cifs) = two_sides("killed");
    killed_and_taken_over(&local, &cifs, "disk-killed");
    killed_and_taken_over(&cifs, &local, "mount-killed");
}
