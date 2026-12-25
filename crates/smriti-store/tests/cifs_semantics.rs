#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity,
    clippy::too_many_lines
)]
//! The folder place on a CIFS mount (SMB 3.0), and the same folder used at once through its
//! local path and through the mount, as it runs in the field. Runs when `SMRITI_CIFS_LOCAL`
//! (the shared folder's path on the server) and `SMRITI_CIFS_MOUNT` (the same folder through
//! the CIFS mount) are set; `scripts/cifs-test.sh` sets up Samba and the mount. Each semantic
//! is printed as HOLDS or FAILS; the ones the place cannot do without are asserted.

use std::fs::{self, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use smriti_store::contract::{self, ContractSetup, PlaceMaker};
use smriti_store::{
    CreatedBy, FaultAt, FolderLimits, FolderPlace, FolderSetup, Key, Place, PlaceError, PlaceId,
    Prefix, Refusal,
};

struct Views {
    local: PathBuf,
    mount: PathBuf,
}

/// A fresh folder seen both ways, or `None` without a CIFS mount.
fn views(label: &str) -> Option<Views> {
    let local = PathBuf::from(std::env::var_os("SMRITI_CIFS_LOCAL")?);
    let mount = PathBuf::from(std::env::var_os("SMRITI_CIFS_MOUNT")?);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("{label}-{nanos}");
    fs::create_dir(local.join(&name)).unwrap();
    Some(Views {
        local: local.join(&name),
        mount: mount.join(&name),
    })
}

struct Maker {
    root: PathBuf,
    view: PathBuf,
}

impl PlaceMaker for Maker {
    type Made = FolderPlace;

    fn open(&self, setup: ContractSetup) -> Result<FolderPlace, PlaceError> {
        let folder_setup = FolderSetup {
            clock: setup.clock,
            faults: Arc::new(setup.faults),
            instance: setup.instance,
            limits: FolderLimits::default(),
        };
        match FolderPlace::open(&self.root, folder_setup.clone()) {
            Err(PlaceError::NotAPlace) => {
                FolderPlace::create(&self.root, PlaceId([7; 16]), folder_setup)
            }
            other => other,
        }
    }

    fn view_folder(&self) -> PathBuf {
        self.view.clone()
    }
}

fn report(name: &str, outcome: Result<String, String>) -> bool {
    match &outcome {
        Ok(detail) => eprintln!("CIFS HOLDS  {name}: {detail}"),
        Err(detail) => eprintln!("CIFS FAILS  {name}: {detail}"),
    }
    outcome.is_ok()
}

fn contract_check<T: std::fmt::Debug>(
    result: Result<T, contract::ContractFailure>,
) -> Result<String, String> {
    result
        .map(|value| format!("{value:?}"))
        .map_err(|failure| format!("{}: {}", failure.check, failure.detail))
}

// covers: REQ-CIFS-001
#[test]
fn the_folder_contract_on_a_cifs_mount() {
    let Some(views) = views("contract") else {
        eprintln!("no CIFS mount configured (SMRITI_CIFS_MOUNT): skipped");
        return;
    };
    let root = views.mount.join("place");
    let view = views.mount.join("view");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&view).unwrap();
    let maker = Maker { root, view };
    let create_only = report("create_only", contract_check(contract::create_only(&maker)));
    let read_back = report("read_back", contract_check(contract::read_back(&maker)));
    let _crash = report(
        "crash_points",
        contract_check(contract::crash_points(&maker)),
    );
    let _fsync = report(
        "fsync_failure",
        contract_check(contract::fsync_failure(&maker)),
    );
    let _hold = report(
        "hold_and_remove",
        contract_check(contract::hold_and_remove(&maker)),
    );
    let _restart = report(
        "hold_unknown_after_restart",
        contract_check(contract::hold_unknown_after_restart(&maker)),
    );
    let _clone = report(
        "clone_or_refuse",
        contract_check(contract::clone_or_refuse(&maker)),
    );
    let _listing = report("listing", contract_check(contract::listing(&maker)));
    let place = maker.open(plain(90)).unwrap();
    let probe = place.probe();
    eprintln!("CIFS probe: {probe:?}");
    let receipt = place.put_new(&Key::new("how/created").unwrap(), &mut &b"x"[..]);
    eprintln!("CIFS receipt: {receipt:?}");
    let _raw = raw_semantics(&views.mount);
    assert!(
        create_only && read_back,
        "create-only and read-back must hold on CIFS"
    );
}

fn plain(instance: u64) -> ContractSetup {
    ContractSetup {
        clock: Arc::default(),
        faults: FaultAt::default(),
        instance,
    }
}

/// The system calls underneath, one by one.
fn raw_semantics(folder: &Path) -> bool {
    let path = folder.join("raw-exclusive");
    fs::write(&path, b"first").unwrap();
    let exclusive = OpenOptions::new().write(true).create_new(true).open(&path);
    let excl = report(
        "O_EXCL create of an existing name",
        match exclusive {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Ok("refused with EEXIST".to_owned())
            }
            other => Err(format!("{other:?}")),
        },
    );
    let other = folder.join("raw-other");
    fs::write(&other, b"second").unwrap();
    let link = fs::hard_link(&other, &path);
    let linked = report(
        "link() onto an existing name",
        match link {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                Ok("refused with EEXIST".to_owned())
            }
            other => Err(format!("{other:?}")),
        },
    );
    let fresh = folder.join("raw-linked");
    let link_new = report(
        "link() to a new name",
        fs::hard_link(&other, &fresh)
            .map(|()| "made".to_owned())
            .map_err(|error| format!("{error} (os error {:?})", error.raw_os_error())),
    );
    let dir_sync = report(
        "fsync of a folder",
        fs::File::open(folder)
            .and_then(|file| file.sync_all())
            .map(|()| "succeeds".to_owned())
            .map_err(|error| format!("{error} (os error {:?})", error.raw_os_error())),
    );
    let file_sync = report(
        "fsync of a file",
        fs::File::open(&path)
            .and_then(|file| file.sync_all())
            .map(|()| "succeeds".to_owned())
            .map_err(|error| error.to_string()),
    );
    excl && linked && link_new && dir_sync && file_sync
}

fn setup_for(instance: u64) -> FolderSetup {
    FolderSetup::new(instance)
}

fn read(place: &FolderPlace, key: &Key) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _count = place.get(key).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

// covers: REQ-CIFS-002
#[test]
fn the_same_folder_through_its_local_path_and_the_mount_at_once() {
    let Some(views) = views("both") else {
        eprintln!("no CIFS mount configured (SMRITI_CIFS_MOUNT): skipped");
        return;
    };
    let local = FolderPlace::create(&views.local, PlaceId([0x31; 16]), setup_for(1)).unwrap();
    let mount = FolderPlace::open(&views.mount, setup_for(2)).unwrap();
    assert_eq!(
        local.id(),
        mount.id(),
        "one place, known by its id both ways"
    );
    let a = Key::new("x/a").unwrap();
    let _receipt = local.put_new(&a, &mut &b"written locally"[..]).unwrap();
    let seen = read(&mount, &a);
    let _ = report(
        "written locally, read at once through the mount",
        if seen == b"written locally" {
            Ok("same bytes".into())
        } else {
            Err(format!("{seen:?}"))
        },
    );
    let b = Key::new("x/b").unwrap();
    let receipt = mount
        .put_new(&b, &mut &b"written through the mount"[..])
        .unwrap();
    eprintln!("CIFS receipt through the mount: {:?}", receipt.created_by);
    assert_eq!(read(&local, &b), b"written through the mount");
    let over_local = mount.put_new(&a, &mut &b"other bytes"[..]);
    let over_mount = local.put_new(&b, &mut &b"other bytes"[..]);
    let never_replaced = matches!(
        over_local,
        Err(PlaceError::Exists {
            same_bytes: false,
            ..
        })
    ) && matches!(
        over_mount,
        Err(PlaceError::Exists {
            same_bytes: false,
            ..
        })
    );
    let _ = report(
        "an existing name is never replaced from the other view",
        if never_replaced {
            Ok("Exists both ways".into())
        } else {
            Err(format!("{over_local:?} / {over_mount:?}"))
        },
    );
    assert!(never_replaced);
    assert_eq!(read(&local, &a), b"written locally");
    race(&local, &mount);
    listings_agree(&local, &mount);
    holds_are_not_shared(&local, &mount, &a);
}

/// Both views create the same names at the same time: exactly one wins each name.
fn race(local: &FolderPlace, mount: &FolderPlace) {
    let rounds = 40;
    let mut both_won = 0;
    let mut replaced = 0;
    for round in 0..rounds {
        let key = Key::new(&format!("race/{round}")).unwrap();
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| local.put_new(&key, &mut &b"left side bytes"[..]).is_ok());
            let right = mount.put_new(&key, &mut &b"right side, longer"[..]).is_ok();
            (left.join().unwrap(), right)
        });
        let bytes = read(local, &key);
        if left && right {
            both_won += 1;
        }
        let winner_kept =
            (left && bytes == b"left side bytes") || (right && bytes == b"right side, longer");
        if !winner_kept {
            replaced += 1;
        }
    }
    let _ = report(
        "racing creates of one name from both views",
        if both_won == 0 && replaced == 0 {
            Ok(format!(
                "one winner in each of {rounds} rounds, never replaced"
            ))
        } else {
            Err(format!(
                "{both_won} rounds with two winners, {replaced} with the winner's bytes replaced"
            ))
        },
    );
    assert_eq!((both_won, replaced), (0, 0));
}

fn listing(place: &FolderPlace) -> Vec<String> {
    let mut keys = Vec::new();
    let _end = place
        .list(&Prefix::root(), &mut |listed| {
            keys.push(format!("{}:{}", listed.key, listed.size));
            std::ops::ControlFlow::Continue(())
        })
        .unwrap();
    keys
}

fn listings_agree(local: &FolderPlace, mount: &FolderPlace) {
    let left = listing(local);
    let right = listing(mount);
    let _ = report(
        "listings agree through both views",
        if left == right {
            Ok(format!("{} keys", left.len()))
        } else {
            Err(format!("{left:?} / {right:?}"))
        },
    );
    assert_eq!(left, right);
}

/// Holds live in one running instance: a hold made through one view does not stop a removal
/// through the other. The guard is to run one instance per place (see docs/cifs.md).
fn holds_are_not_shared(local: &FolderPlace, mount: &FolderPlace, key: &Key) {
    let _ticket = local.hold(key, Duration::from_secs(600)).unwrap();
    let refused = local.remove(key, local.now().plus(Duration::from_secs(60)));
    assert!(matches!(refused, Err(PlaceError::Refused(Refusal::Held))));
    let other = mount.remove(key, mount.now().plus(Duration::from_secs(60)));
    let _ = report(
        "a hold through one view stops a removal through the other",
        match other {
            Err(PlaceError::Refused(Refusal::Held)) => Ok("refused".into()),
            other => Err(format!(
                "removal through the mount: {other:?} (holds live in one instance)"
            )),
        },
    );
    let _unused = CreatedBy::RenameNoReplace;
}
