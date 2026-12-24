#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity
)]
//! The folder place against the contract every place must pass, plus what only a folder has:
//! the sweep of temporary files, the probe, the listing bound and the id file.
//!
//! The folder lies under `SMRITI_TEST_ROOT` (default: the system's temporary folder), so the same
//! tests run on tmpfs, ext4, overlayfs, Btrfs or XFS by pointing that variable at them.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_store::contract::{self, CloneOutcome, ContractSetup, PlaceMaker};
use smriti_store::{
    Capability, CloneRefusal, FaultAt, FolderLimits, FolderPlace, FolderSetup, Key, Place,
    PlaceError, PlaceId, Prefix, PutStep, ReadBack,
};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh, empty folder for one test.
fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-store-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

struct FolderMaker {
    root: PathBuf,
    view: PathBuf,
}

impl FolderMaker {
    fn new(label: &str) -> FolderMaker {
        let base = fresh_folder(label);
        let root = base.join("place");
        let view = base.join("view");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&view).unwrap();
        FolderMaker { root, view }
    }
}

impl PlaceMaker for FolderMaker {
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
                FolderPlace::create(&self.root, PlaceId([3; 16]), folder_setup)
            }
            other => other,
        }
    }

    fn view_folder(&self) -> PathBuf {
        self.view.clone()
    }
}

// covers: REQ-STORE-001
#[test]
fn an_existing_key_is_never_replaced() {
    contract::create_only(&FolderMaker::new("create")).unwrap();
}

// covers: REQ-STORE-002
#[test]
fn the_receipt_hash_is_read_back() {
    contract::read_back(&FolderMaker::new("readback")).unwrap();
}

// covers: REQ-STORE-003
#[test]
fn a_crash_at_any_step_leaves_nothing_half_named() {
    contract::crash_points(&FolderMaker::new("crash")).unwrap();
}

// covers: REQ-STORE-004
#[test]
fn a_failed_fsync_gives_no_receipt_and_no_file() {
    contract::fsync_failure(&FolderMaker::new("fsync")).unwrap();
}

// covers: REQ-STORE-005
#[test]
fn holds_block_removal_and_end_on_the_holders_clock() {
    contract::hold_and_remove(&FolderMaker::new("hold")).unwrap();
}

// covers: REQ-STORE-006
#[test]
fn a_restarted_holder_does_not_know_its_holds() {
    contract::hold_unknown_after_restart(&FolderMaker::new("restart")).unwrap();
}

// covers: REQ-STORE-007
#[test]
fn a_clone_shares_or_is_refused_without_copying() {
    let outcome = contract::clone_or_refuse(&FolderMaker::new("clone")).unwrap();
    // Seen on the build box's tmpfs, ext4 and overlayfs: refused. On Btrfs or XFS: shared.
    eprintln!("clone outcome on this file system: {outcome:?}");
    assert!(matches!(
        outcome,
        CloneOutcome::Shared | CloneOutcome::Refused
    ));
}

// covers: REQ-STORE-008
#[test]
fn a_listing_is_ordered_complete_and_stoppable() {
    contract::listing(&FolderMaker::new("list")).unwrap();
}

fn plain_place(maker: &FolderMaker, instance: u64) -> FolderPlace {
    maker
        .open(ContractSetup {
            clock: Arc::default(),
            faults: FaultAt::default(),
            instance,
        })
        .unwrap()
}

// covers: REQ-STORE-009
#[test]
fn the_sweep_removes_what_a_crash_left() {
    let maker = FolderMaker::new("sweep");
    let place = plain_place(&maker, 1);
    let setup = ContractSetup {
        clock: Arc::default(),
        faults: FaultAt {
            crash_after: Some(PutStep::FileSynced),
            fsync_fails: None,
        },
        instance: 2,
    };
    let broken = maker.open(setup).unwrap();
    let key = Key::new("sweep/a").unwrap();
    assert!(broken.put_new(&key, &mut &b"left over"[..]).is_err());
    drop(broken);
    assert_eq!(place.sweep_temporary_files().unwrap(), 1);
    assert_eq!(place.sweep_temporary_files().unwrap(), 0);
    assert!(place.put_new(&key, &mut &b"written again"[..]).is_ok());
}

// covers: REQ-STORE-010
#[test]
fn the_probe_measures_the_folder() {
    let maker = FolderMaker::new("probe");
    let place = FolderPlace::open(&maker.root, FolderSetup::new(1))
        .or_else(|_| FolderPlace::create(&maker.root, PlaceId([4; 16]), FolderSetup::new(1)))
        .unwrap();
    let capabilities = place.probe().unwrap();
    eprintln!("probe: {capabilities:?}");
    assert_eq!(capabilities.fsync_cost.samples, 8);
    assert!(capabilities.fsync_cost.min_ns <= capabilities.fsync_cost.median_ns);
    assert!(capabilities.fsync_cost.median_ns <= capabilities.fsync_cost.max_ns);
    if cfg!(target_os = "linux") {
        assert_eq!(capabilities.rename_no_replace, Capability::Yes);
        assert_eq!(capabilities.directory_sync, Capability::Yes);
    }
    assert_eq!(
        place.sweep_temporary_files().unwrap(),
        0,
        "the probe cleans up"
    );
    let receipt = place
        .put_new(&Key::new("p").unwrap(), &mut &b"x"[..])
        .unwrap();
    let advised = capabilities.cache_drop_advice == Capability::Yes;
    assert_eq!(receipt.read_back == ReadBack::AfterCacheDropAdvice, advised);
}

// covers: REQ-STORE-011
#[test]
fn a_folder_larger_than_the_bound_is_refused() {
    let maker = FolderMaker::new("bound");
    let mut setup = FolderSetup::new(1);
    setup.limits.entries_per_folder_max = 3;
    let place = FolderPlace::create(&maker.root, PlaceId([5; 16]), setup).unwrap();
    for name in ["g/1", "g/2", "g/3", "g/4"] {
        let _receipt = place
            .put_new(&Key::new(name).unwrap(), &mut &b"x"[..])
            .unwrap();
    }
    let result = place.list(&Prefix::new("g").unwrap(), &mut |_listed| {
        std::ops::ControlFlow::Continue(())
    });
    assert!(matches!(
        result,
        Err(PlaceError::DirectoryTooLarge { entries_max: 3 })
    ));
}

// covers: REQ-STORE-012
#[test]
fn a_place_is_known_by_its_id_not_its_path() {
    let maker = FolderMaker::new("id");
    let id = PlaceId([9; 16]);
    let _created = FolderPlace::create(&maker.root, id, FolderSetup::new(1)).unwrap();
    let moved = maker.root.with_file_name("moved");
    fs::rename(&maker.root, &moved).unwrap();
    assert_eq!(
        FolderPlace::open(&moved, FolderSetup::new(2)).unwrap().id(),
        id
    );
    assert!(FolderPlace::create(&moved, id, FolderSetup::new(3)).is_err());
    let empty = fresh_folder("not-a-place");
    assert!(matches!(
        FolderPlace::open(&empty, FolderSetup::new(4)),
        Err(PlaceError::NotAPlace)
    ));
}

// covers: REQ-STORE-007
#[test]
fn a_clone_into_the_place_itself_is_refused() {
    let maker = FolderMaker::new("clone-inside");
    let place = plain_place(&maker, 1);
    let key = Key::new("c").unwrap();
    let _receipt = place.put_new(&key, &mut &b"x"[..]).unwrap();
    let inside = maker.root.join("view-inside");
    let result = place.clone_to(&key, &inside);
    let refused = matches!(
        result,
        Err(PlaceError::CloneRefused {
            reason: CloneRefusal::DestinationInsidePlace,
            ..
        })
    );
    assert!(refused, "{result:?}");
    assert!(!inside.exists());
}

// covers: REQ-STORE-003
#[test]
fn the_receipt_comes_only_after_every_step() {
    let maker = FolderMaker::new("order");
    let place = plain_place(&maker, 1);
    let receipt = place
        .put_new(&Key::new("o/a").unwrap(), &mut &b"ordered"[..])
        .unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(receipt.created_by, smriti_store::CreatedBy::RenameNoReplace);
        assert_eq!(receipt.directory_sync, smriti_store::DirectorySync::Synced);
    }
    assert_eq!(receipt.sha256, smriti_store::sha256_bytes(b"ordered"));
}

// covers: REQ-STORE-009
#[test]
fn a_restart_with_the_same_instance_number_still_writes() {
    let maker = FolderMaker::new("same-instance");
    let crash = FaultAt {
        crash_after: Some(PutStep::Written),
        fsync_fails: None,
    };
    let setup = ContractSetup {
        clock: Arc::default(),
        faults: crash,
        instance: 7,
    };
    let broken = maker.open(setup).unwrap();
    assert!(
        broken
            .put_new(&Key::new("s/a").unwrap(), &mut &b"x"[..])
            .is_err()
    );
    drop(broken);
    let place = plain_place(&maker, 7);
    assert!(
        place
            .put_new(&Key::new("s/a").unwrap(), &mut &b"x"[..])
            .is_ok()
    );
    assert_eq!(place.sweep_temporary_files().unwrap(), 1);
}
