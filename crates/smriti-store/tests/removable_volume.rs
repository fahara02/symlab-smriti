#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity
)]
//! The removable-volume place against the contract every place must pass, plus what only a
//! volume has: its label, its manifest, and recognition without writing.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_store::contract::{self, CloneOutcome, ContractSetup, PlaceMaker};
use smriti_store::{
    ArchiveId, Depth, FolderLimits, FolderPlace, FolderSetup, Key, Place, PlaceError, PlaceId,
    Recognition, RemovablePlace, VolumeError, VolumeLabel, read_label, read_manifest, recognise,
    sha256_bytes,
};

static NEXT: AtomicU32 = AtomicU32::new(0);

const OURS: ArchiveId = ArchiveId([0xa1; 16]);
const THEIRS: ArchiveId = ArchiveId([0xb2; 16]);

fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-volume-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn label(volume: u8, archive: ArchiveId) -> VolumeLabel {
    VolumeLabel {
        volume: PlaceId([volume; 16]),
        archive,
        first_written_ms: 1_800_000_000_000,
        media_life_days: Some(3_650),
    }
}

struct VolumeMaker {
    root: PathBuf,
    view: PathBuf,
}

impl VolumeMaker {
    fn new(name: &str) -> VolumeMaker {
        let base = fresh_folder(name);
        let root = base.join("volume");
        let view = base.join("view");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&view).unwrap();
        VolumeMaker { root, view }
    }
}

impl PlaceMaker for VolumeMaker {
    type Made = RemovablePlace;

    fn open(&self, setup: ContractSetup) -> Result<RemovablePlace, PlaceError> {
        let folder_setup = FolderSetup {
            clock: setup.clock,
            faults: Arc::new(setup.faults),
            instance: setup.instance,
            limits: FolderLimits::default(),
        };
        let opened = match RemovablePlace::open(&self.root, folder_setup.clone()) {
            Err(VolumeError::NoLabel) => {
                RemovablePlace::create(&self.root, label(3, OURS), folder_setup)
            }
            other => other,
        };
        opened.map_err(|error| {
            let VolumeError::Place(error) = error else {
                panic!("volume: {error:?}");
            };
            error
        })
    }

    fn view_folder(&self) -> PathBuf {
        self.view.clone()
    }
}

// covers: REQ-VOLUME-001
#[test]
fn a_volume_passes_the_whole_contract() {
    contract::create_only(&VolumeMaker::new("create")).unwrap();
    contract::read_back(&VolumeMaker::new("readback")).unwrap();
    contract::crash_points(&VolumeMaker::new("crash")).unwrap();
    contract::fsync_failure(&VolumeMaker::new("fsync")).unwrap();
    contract::hold_and_remove(&VolumeMaker::new("hold")).unwrap();
    contract::hold_unknown_after_restart(&VolumeMaker::new("restart")).unwrap();
    let outcome = contract::clone_or_refuse(&VolumeMaker::new("clone")).unwrap();
    assert!(matches!(
        outcome,
        CloneOutcome::Shared | CloneOutcome::Refused
    ));
    contract::listing(&VolumeMaker::new("list")).unwrap();
}

fn create(root: &Path, volume: u8, archive: ArchiveId) -> RemovablePlace {
    RemovablePlace::create(root, label(volume, archive), FolderSetup::new(1)).unwrap()
}

fn put(place: &RemovablePlace, key: &str, bytes: &[u8]) {
    let _receipt = place
        .put_new(&Key::new(key).unwrap(), &mut &bytes[..])
        .unwrap();
}

fn file_path(root: &Path, key: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(key.split('/'));
    path
}

// covers: REQ-VOLUME-002, REQ-VOLUME-003
#[test]
fn the_label_and_manifest_follow_every_write_and_removal() {
    let root = fresh_folder("book");
    let place = create(&root, 4, OURS);
    put(&place, "a/1", b"one");
    put(&place, "b/2", b"two!");
    let key = Key::new("a/1").unwrap();
    let before = place.now().plus(std::time::Duration::from_secs(60));
    assert!(place.remove(&key, before).is_ok());
    let manifest = read_manifest(&root).unwrap();
    assert_eq!(manifest.len(), 1);
    let entry = manifest.get(&Key::new("b/2").unwrap()).unwrap();
    assert_eq!((entry.size, entry.sha256), (4, sha256_bytes(b"two!")));
    assert_eq!(place.manifest().unwrap(), manifest);
    assert_eq!(read_label(&root).unwrap(), Some(label(4, OURS)));
    drop(place);
    let again = RemovablePlace::open(&root, FolderSetup::new(2)).unwrap();
    assert_eq!(again.manifest().unwrap().encode(), manifest.encode());
    assert_eq!(again.id(), PlaceId([4; 16]));
    assert!(matches!(
        RemovablePlace::create(&root, label(5, OURS), FolderSetup::new(3)),
        Err(VolumeError::LabelExists)
    ));
}

// covers: REQ-VOLUME-003
#[test]
fn a_manifest_line_lost_to_a_crash_is_written_again() {
    let root = fresh_folder("lost-line");
    let place = create(&root, 6, OURS);
    put(&place, "a", b"kept");
    drop(place);
    // As if the file was named and the crash came before its manifest line.
    let manifest = root.join(".smriti").join("volume-manifest");
    let text = fs::read_to_string(&manifest).unwrap();
    let cut = text.lines().next().unwrap().len() + 1;
    fs::write(&manifest, format!("{}+ 4 ab", &text[..cut])).unwrap();
    let place = RemovablePlace::open(&root, FolderSetup::new(2)).unwrap();
    assert!(place.manifest().unwrap().is_empty());
    let again = place.put_new(&Key::new("a").unwrap(), &mut &b"kept"[..]);
    assert!(matches!(
        again,
        Err(PlaceError::Exists {
            same_bytes: true,
            ..
        })
    ));
    put(&place, "b", b"new");
    assert_eq!(read_manifest(&root).unwrap().len(), 2);
    assert_eq!(
        recognise(&root, OURS, Depth::Hashes).unwrap(),
        Recognition::Ours {
            label: label(6, OURS)
        }
    );
}

/// Every path below `root` with its bytes, sorted.
fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path.clone());
                found.push((path, Vec::new()));
            } else {
                let bytes = fs::read(&path).unwrap();
                found.push((path, bytes));
            }
        }
    }
    found.sort();
    found
}

// covers: REQ-VOLUME-004
#[test]
fn recognition_tells_ours_unknown_and_another_archives_without_writing() {
    let ours = fresh_folder("ours");
    let place = create(&ours, 7, OURS);
    put(&place, "x/1", b"bytes");
    drop(place);
    let before = snapshot(&ours);
    let found = recognise(&ours, OURS, Depth::Hashes).unwrap();
    assert_eq!(
        found,
        Recognition::Ours {
            label: label(7, OURS)
        }
    );
    assert!(found.is_ours());
    let theirs = recognise(&ours, THEIRS, Depth::Hashes).unwrap();
    assert_eq!(
        theirs,
        Recognition::OtherArchive {
            label: label(7, OURS)
        }
    );
    assert_eq!(snapshot(&ours), before, "recognition wrote");
}

// covers: REQ-VOLUME-004
#[test]
fn a_folder_without_a_label_is_unknown_and_left_untouched() {
    let blank = fresh_folder("blank");
    fs::write(blank.join("holiday.jpg"), b"someone's file").unwrap();
    let blank_before = snapshot(&blank);
    assert_eq!(
        recognise(&blank, OURS, Depth::Hashes).unwrap(),
        Recognition::Unknown
    );
    assert!(matches!(
        RemovablePlace::open(&blank, FolderSetup::new(1)),
        Err(VolumeError::NoLabel)
    ));
    // A folder place without a label is not a volume either.
    let bare = fresh_folder("bare");
    let _folder = FolderPlace::create(&bare, PlaceId([8; 16]), FolderSetup::new(1)).unwrap();
    assert_eq!(
        recognise(&bare, OURS, Depth::Sizes).unwrap(),
        Recognition::Unknown
    );
    assert_eq!(
        snapshot(&blank),
        blank_before,
        "an unknown volume was written"
    );
}

// covers: REQ-VOLUME-005
#[test]
fn files_edited_while_away_are_missing_extra_or_changed() {
    let root = fresh_folder("edited");
    let place = create(&root, 9, OURS);
    put(&place, "k/gone", b"to be deleted");
    put(&place, "k/resized", b"short");
    put(&place, "k/same-size", b"abcdef");
    put(&place, "k/kept", b"untouched");
    drop(place);
    fs::remove_file(file_path(&root, "k/gone")).unwrap();
    fs::write(file_path(&root, "k/resized"), b"much longer now").unwrap();
    fs::write(file_path(&root, "k/same-size"), b"abcdeX").unwrap();
    fs::write(file_path(&root, "k/stray"), b"put there by hand").unwrap();
    let keys =
        |names: &[&str]| -> Vec<Key> { names.iter().map(|name| Key::new(name).unwrap()).collect() };
    let deep = recognise(&root, OURS, Depth::Hashes).unwrap();
    assert_eq!(
        deep,
        Recognition::OursWithDifferences {
            label: label(9, OURS),
            missing: keys(&["k/gone"]),
            extra: keys(&["k/stray"]),
            changed: keys(&["k/resized", "k/same-size"]),
        }
    );
    let quick = recognise(&root, OURS, Depth::Sizes).unwrap();
    let Recognition::OursWithDifferences { changed, .. } = quick else {
        panic!("{quick:?}");
    };
    assert_eq!(
        changed,
        keys(&["k/resized"]),
        "sizes alone miss a same-size change"
    );
}

// covers: REQ-VOLUME-002
#[test]
fn a_label_that_disagrees_with_the_place_is_refused() {
    let root = fresh_folder("disagree");
    let place = create(&root, 10, OURS);
    drop(place);
    let path = root.join(".smriti").join("volume-label");
    fs::remove_file(&path).unwrap();
    fs::write(&path, label(11, OURS).encode()).unwrap();
    assert!(matches!(
        RemovablePlace::open(&root, FolderSetup::new(2)),
        Err(VolumeError::LabelDisagrees { .. })
    ));
    assert!(matches!(
        recognise(&root, OURS, Depth::Sizes),
        Err(VolumeError::LabelDisagrees { .. })
    ));
    fs::write(&path, b"not a label\n").unwrap();
    assert!(matches!(
        recognise(&root, OURS, Depth::Sizes),
        Err(VolumeError::LabelUnreadable(_))
    ));
}
