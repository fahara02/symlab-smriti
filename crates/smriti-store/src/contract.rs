//! The contract every place must pass. A place's own tests give a [`PlaceMaker`] and call each
//! check; a failure names the check and what was seen. The checks drive time by hand through a
//! [`ManualClock`] and break writes through a [`FaultAt`] hook.

use std::io::Read;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::digest::sha256_bytes;
use crate::error::{PlaceError, Refusal, SyncTarget};
use crate::fault::{FaultAt, PutStep};
use crate::ids::{Mono, MonotonicClock};
use crate::key::{Key, Prefix};
use crate::place::{HoldStatus, ListEnd, Place, Removed};

/// A clock moved only by hand.
#[derive(Debug, Default)]
pub struct ManualClock {
    nanos: AtomicU64,
}

impl ManualClock {
    /// Moves the clock forward by `duration`.
    pub fn advance(&self, duration: Duration) {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        let _previous = self.nanos.fetch_add(nanos, Ordering::SeqCst);
    }
}

impl MonotonicClock for ManualClock {
    fn now(&self) -> Mono {
        Mono(self.nanos.load(Ordering::SeqCst))
    }
}

/// What a place is (re)opened with by the contract.
#[derive(Clone)]
pub struct ContractSetup {
    /// The clock to measure holds on.
    pub clock: Arc<ManualClock>,
    /// Where to break writes.
    pub faults: FaultAt,
    /// The running instance's number; a new number means a restart.
    pub instance: u64,
}

/// Opens one place for the contract, again and again, as a restarting program would.
pub trait PlaceMaker {
    /// The kind of place.
    type Made: Place;
    /// Opens the place (creating it the first time) with `setup`.
    fn open(&self, setup: ContractSetup) -> Result<Self::Made, PlaceError>;
    /// A folder outside the place where clones may be made.
    fn view_folder(&self) -> PathBuf;
}

/// A broken promise: the check's name and what was seen.
#[derive(Debug)]
pub struct ContractFailure {
    /// The check.
    pub check: &'static str,
    /// What was seen.
    pub detail: String,
}

/// How a clone check ended; both are allowed, copying is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneOutcome {
    /// The clone was made and has the same bytes.
    Shared,
    /// The clone was refused and nothing was left at the destination.
    Refused,
}

type Checked<T> = Result<T, ContractFailure>;

/// Fails `check` with `detail` unless `holds`.
fn expect(holds: bool, check: &'static str, detail: impl FnOnce() -> String) -> Checked<()> {
    if holds {
        Ok(())
    } else {
        Err(ContractFailure {
            check,
            detail: detail(),
        })
    }
}

fn failed(check: &'static str) -> impl FnOnce(PlaceError) -> ContractFailure {
    move |error| ContractFailure {
        check,
        detail: format!("unexpected error: {error}"),
    }
}

fn key(check: &'static str, text: &str) -> Checked<Key> {
    Key::new(text).map_err(|problem| ContractFailure {
        check,
        detail: format!("{problem:?}"),
    })
}

fn plain(instance: u64) -> ContractSetup {
    ContractSetup {
        clock: Arc::new(ManualClock::default()),
        faults: FaultAt::default(),
        instance,
    }
}

fn read_all(place: &impl Place, check: &'static str, key: &Key) -> Checked<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut reader = place.get(key).map_err(failed(check))?;
    let _count = reader
        .read_to_end(&mut bytes)
        .map_err(|error| ContractFailure {
            check,
            detail: error.to_string(),
        })?;
    Ok(bytes)
}

/// An existing key is never replaced, and the place says whether its bytes are the same.
pub fn create_only(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "create_only";
    let place = maker.open(plain(1)).map_err(failed(CHECK))?;
    let name = key(CHECK, "create-only/a")?;
    let _receipt = place
        .put_new(&name, &mut &b"first"[..])
        .map_err(failed(CHECK))?;
    let other = place.put_new(&name, &mut &b"second, longer"[..]);
    let replaced = matches!(
        other,
        Err(PlaceError::Exists {
            same_bytes: false,
            ..
        })
    );
    expect(replaced, CHECK, || format!("other bytes: {other:?}"))?;
    let same = place.put_new(&name, &mut &b"first"[..]);
    let kept = matches!(
        same,
        Err(PlaceError::Exists {
            same_bytes: true,
            ..
        })
    );
    expect(kept, CHECK, || format!("same bytes: {same:?}"))?;
    let bytes = read_all(&place, CHECK, &name)?;
    expect(bytes == b"first", CHECK, || {
        "the original changed".to_owned()
    })
}

/// The receipt's hash and size are those of the bytes, and get and head agree.
pub fn read_back(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "read_back";
    let place = maker.open(plain(1)).map_err(failed(CHECK))?;
    let sizes: [usize; 3] = [0, 1, 300_000];
    for (index, size) in sizes.into_iter().enumerate() {
        let content: Vec<u8> = (0..size)
            .map(|at| u8::try_from(at.checked_rem(251).unwrap_or(0)).unwrap_or(0))
            .collect();
        let name = key(CHECK, &format!("read-back/{index}"))?;
        let receipt = place
            .put_new(&name, &mut content.as_slice())
            .map_err(failed(CHECK))?;
        expect(receipt.sha256 == sha256_bytes(&content), CHECK, || {
            "receipt hash".to_owned()
        })?;
        let size_u64 = u64::try_from(size).unwrap_or(u64::MAX);
        expect(receipt.size == size_u64, CHECK, || {
            format!("receipt size {}", receipt.size)
        })?;
        let head = place.head(&name).map_err(failed(CHECK))?;
        expect(head.size == size_u64, CHECK, || {
            format!("head size {}", head.size)
        })?;
        let bytes = read_all(&place, CHECK, &name)?;
        expect(bytes == content, CHECK, || {
            "get returned other bytes".to_owned()
        })?;
    }
    Ok(())
}

/// A crash after any step leaves the key absent (before the final name) or present with the
/// offered bytes (after it); writing again then succeeds or reports the same bytes.
pub fn crash_points(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "crash_points";
    let content = b"bytes that must survive or vanish whole";
    for (index, step) in PutStep::ALL.into_iter().enumerate() {
        let name = key(CHECK, &format!("crash/{index}"))?;
        let instance = u64::try_from(index)
            .unwrap_or(0)
            .saturating_mul(2)
            .saturating_add(100);
        let mut setup = plain(instance);
        setup.faults.crash_after = Some(step);
        let broken = maker.open(setup).map_err(failed(CHECK))?;
        let crashed = broken.put_new(&name, &mut &content[..]);
        let stopped = matches!(crashed, Err(PlaceError::Crashed { after }) if after == step);
        expect(stopped, CHECK, || format!("{step:?}: {crashed:?}"))?;
        drop(broken);
        let place = maker
            .open(plain(instance.saturating_add(1)))
            .map_err(failed(CHECK))?;
        let present = place.head(&name).is_ok();
        let named = step >= PutStep::Renamed;
        expect(present == named, CHECK, || {
            format!("{step:?}: present {present}")
        })?;
        let again = place.put_new(&name, &mut &content[..]);
        let fine = if named {
            matches!(
                again,
                Err(PlaceError::Exists {
                    same_bytes: true,
                    ..
                })
            )
        } else {
            again.is_ok()
        };
        expect(fine, CHECK, || format!("{step:?}: again {again:?}"))?;
        let bytes = read_all(&place, CHECK, &name)?;
        expect(bytes == content, CHECK, || format!("{step:?}: other bytes"))?;
    }
    Ok(())
}

/// A failed fsync gives no receipt and leaves no file at the key.
pub fn fsync_failure(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "fsync_failure";
    for (index, target) in [SyncTarget::File, SyncTarget::Directory]
        .into_iter()
        .enumerate()
    {
        let name = key(CHECK, &format!("fsync/{index}"))?;
        let mut setup = plain(20);
        setup.faults.fsync_fails = Some(target);
        let broken = maker.open(setup).map_err(failed(CHECK))?;
        let result = broken.put_new(&name, &mut &b"unknown content"[..]);
        let refused = matches!(result, Err(PlaceError::FsyncFailed { target: seen, .. })
            if seen == target);
        expect(refused, CHECK, || format!("{target:?}: {result:?}"))?;
        let absent = matches!(broken.head(&name), Err(PlaceError::NotFound(_)));
        expect(absent, CHECK, || {
            format!("{target:?}: a file was left at the key")
        })?;
        drop(broken);
        let place = maker.open(plain(21)).map_err(failed(CHECK))?;
        let rewritten = place.put_new(&name, &mut &b"rewritten from source"[..]);
        expect(rewritten.is_ok(), CHECK, || {
            format!("{target:?}: rewrite {rewritten:?}")
        })?;
    }
    Ok(())
}

/// A held key is not removed; a removal at or after its deadline is refused; holds end on the
/// holder's clock.
pub fn hold_and_remove(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "hold_and_remove";
    let setup = plain(30);
    let clock = Arc::clone(&setup.clock);
    let place = maker.open(setup).map_err(failed(CHECK))?;
    let name = key(CHECK, "hold/a")?;
    let _receipt = place
        .put_new(&name, &mut &b"held"[..])
        .map_err(failed(CHECK))?;
    let ticket = place
        .hold(&name, Duration::from_secs(10))
        .map_err(failed(CHECK))?;
    let status = place.hold_status(&ticket).map_err(failed(CHECK))?;
    let full = Duration::from_secs(10);
    expect(
        status == HoldStatus::Active { remaining: full },
        CHECK,
        || format!("{status:?}"),
    )?;
    let early = place.remove(&name, place.now().plus(Duration::from_secs(60)));
    let held = matches!(early, Err(PlaceError::Refused(Refusal::Held)));
    expect(held, CHECK, || format!("removed while held: {early:?}"))?;
    clock.advance(Duration::from_secs(10));
    let status = place.hold_status(&ticket).map_err(failed(CHECK))?;
    expect(status == HoldStatus::Ended, CHECK, || {
        format!("after end: {status:?}")
    })?;
    remove_only_before_deadline(&place, &name)
}

/// After a hold ended: a removal at its deadline is refused, one before it is done, once.
fn remove_only_before_deadline(place: &impl Place, name: &Key) -> Checked<()> {
    const CHECK: &str = "hold_and_remove";
    let late = place.remove(name, place.now());
    let refused = matches!(late, Err(PlaceError::Refused(Refusal::DeadlinePassed)));
    expect(refused, CHECK, || {
        format!("removed after deadline: {late:?}")
    })?;
    let in_time = place.remove(name, place.now().plus(Duration::from_secs(1)));
    expect(matches!(in_time, Ok(Removed::Done)), CHECK, || {
        format!("{in_time:?}")
    })?;
    let again = place.remove(name, place.now().plus(Duration::from_secs(1)));
    expect(matches!(again, Ok(Removed::AlreadyAbsent)), CHECK, || {
        format!("{again:?}")
    })?;
    let missing = place.hold(name, Duration::from_secs(1));
    let refused = matches!(missing, Err(PlaceError::NotFound(_)));
    expect(refused, CHECK, || {
        format!("held a missing key: {missing:?}")
    })
}

/// After the holder restarts, its earlier tickets are unknown, never ended.
pub fn hold_unknown_after_restart(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "hold_unknown_after_restart";
    let place = maker.open(plain(40)).map_err(failed(CHECK))?;
    let name = key(CHECK, "restart/a")?;
    let _receipt = place
        .put_new(&name, &mut &b"held"[..])
        .map_err(failed(CHECK))?;
    let ticket = place
        .hold(&name, Duration::from_secs(1))
        .map_err(failed(CHECK))?;
    drop(place);
    let restarted = maker.open(plain(41)).map_err(failed(CHECK))?;
    let status = restarted.hold_status(&ticket).map_err(failed(CHECK))?;
    expect(status == HoldStatus::Unknown, CHECK, || {
        format!("{status:?}")
    })
}

/// A clone either shares the bytes or is refused with nothing left behind: never a copy into
/// the place, never a fallback.
pub fn clone_or_refuse(maker: &impl PlaceMaker) -> Checked<CloneOutcome> {
    const CHECK: &str = "clone_or_refuse";
    let place = maker.open(plain(50)).map_err(failed(CHECK))?;
    let name = key(CHECK, "clone/a")?;
    let content = b"bytes a view may share";
    let _receipt = place
        .put_new(&name, &mut &content[..])
        .map_err(failed(CHECK))?;
    let destination = maker.view_folder().join("clone-a");
    match place.clone_to(&name, &destination) {
        Ok(_cloned) => {
            let bytes = std::fs::read(&destination).map_err(|error| ContractFailure {
                check: CHECK,
                detail: error.to_string(),
            })?;
            expect(bytes == content, CHECK, || {
                "the clone has other bytes".to_owned()
            })?;
            Ok(CloneOutcome::Shared)
        }
        Err(PlaceError::CloneRefused { .. }) => {
            let left = destination.exists();
            expect(!left, CHECK, || "a refused clone left a file".to_owned())?;
            Ok(CloneOutcome::Refused)
        }
        Err(error) => Err(failed(CHECK)(error)),
    }
}

/// A listing visits every key under the prefix once, in order, and can be stopped.
pub fn listing(maker: &impl PlaceMaker) -> Checked<()> {
    const CHECK: &str = "listing";
    let place = maker.open(plain(60)).map_err(failed(CHECK))?;
    let names = ["list/b/1", "list/a/2", "list/a/1", "list/c", "other/x"];
    for name in names {
        let name = key(CHECK, name)?;
        let _receipt = place
            .put_new(&name, &mut &b"12"[..])
            .map_err(failed(CHECK))?;
    }
    let prefix = Prefix::new("list")
        .map_err(PlaceError::from)
        .map_err(failed(CHECK))?;
    let mut seen: Vec<String> = Vec::new();
    let end = place
        .list(&prefix, &mut |listed| {
            seen.push(format!("{}:{}", listed.key, listed.size));
            ControlFlow::Continue(())
        })
        .map_err(failed(CHECK))?;
    let wanted = ["list/a/1:2", "list/a/2:2", "list/b/1:2", "list/c:2"];
    expect(seen == wanted, CHECK, || format!("listed {seen:?}"))?;
    expect(end == ListEnd::Complete { count: 4 }, CHECK, || {
        format!("{end:?}")
    })?;
    let mut visits: u32 = 0;
    let stopped = place
        .list(&prefix, &mut |_listed| {
            visits = visits.saturating_add(1);
            if visits == 2 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .map_err(failed(CHECK))?;
    expect(stopped == ListEnd::Stopped { count: 2 }, CHECK, || {
        format!("{stopped:?}")
    })
}
