#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity
)]
//! The folder place with sealing on, against the whole contract, and what sealing adds: a key
//! file never on the same place, the plain hash as identity, damage and an unknown key refused.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_store::contract::{self, ContractSetup, PlaceMaker};
use smriti_store::contract_sealing::SealedMaker;
use smriti_store::{
    FolderLimits, FolderPlace, FolderSetup, KEY_FILE_HEADER, Key, MAGIC_V2, MemoryKeys, Place,
    PlaceError, PlaceId, PlaceLocation, SealFault, SealKey, SealedPlace, sha256_bytes,
    write_new_key_file,
};

static NEXT: AtomicU32 = AtomicU32::new(0);

fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-sealed-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

struct FolderMaker {
    root: PathBuf,
    view: PathBuf,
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
                FolderPlace::create(&self.root, PlaceId([6; 16]), folder_setup)
            }
            other => other,
        }
    }

    fn view_folder(&self) -> PathBuf {
        self.view.clone()
    }
}

/// A sealed folder maker, its data keys in memory.
fn sealed(label: &str) -> (SealedMaker<FolderMaker>, PathBuf) {
    let base = fresh_folder(label);
    let root = base.join("place");
    let view = base.join("view");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&view).unwrap();
    let maker = SealedMaker {
        inner: FolderMaker { root, view },
        keys: MemoryKeys::new().unwrap(),
    };
    (maker, base)
}

// covers: REQ-SEAL-001
#[test]
fn the_sealed_folder_passes_the_whole_contract() {
    let (maker, _base) = sealed("contract");
    contract::create_only(&maker).unwrap();
    contract::read_back(&maker).unwrap();
    contract::crash_points(&maker).unwrap();
    contract::fsync_failure(&maker).unwrap();
    contract::hold_and_remove(&maker).unwrap();
    contract::hold_unknown_after_restart(&maker).unwrap();
    let outcome = contract::clone_or_refuse(&maker).unwrap();
    assert_eq!(outcome, contract::CloneOutcome::Refused);
    contract::listing(&maker).unwrap();
}

fn plain_place(maker: &SealedMaker<FolderMaker>) -> SealedPlace<FolderPlace> {
    maker
        .open(ContractSetup {
            clock: Arc::default(),
            faults: smriti_store::FaultAt::default(),
            instance: 1,
        })
        .unwrap()
}

// covers: REQ-SEAL-002
#[test]
fn the_identity_is_the_plain_hash_and_the_place_holds_only_sealed_bytes() {
    let (maker, _base) = sealed("identity");
    let place = plain_place(&maker);
    let content = b"plain words that must not be readable at the place".repeat(100);
    let key = Key::new("i/a").unwrap();
    let receipt = place.put_new(&key, &mut content.as_slice()).unwrap();
    assert_eq!(receipt.sha256, sha256_bytes(&content));
    assert_eq!(receipt.size, u64::try_from(content.len()).unwrap());
    let raw = fs::read(maker.inner.root.join("i").join("a")).unwrap();
    assert!(raw.starts_with(MAGIC_V2));
    assert!(!raw.windows(11).any(|window| window == b"plain words"));
    assert_ne!(sha256_bytes(&raw), receipt.sha256);
    let mut back = Vec::new();
    let _count = place.get(&key).unwrap().read_to_end(&mut back).unwrap();
    assert_eq!(back, content);
}

// covers: REQ-SEAL-003
#[test]
fn a_key_file_inside_the_place_is_refused() {
    let base = fresh_folder("key-inside");
    let root = base.join("place");
    fs::create_dir(&root).unwrap();
    let _place = FolderPlace::create(&root, PlaceId([2; 16]), FolderSetup::new(1)).unwrap();
    let inside = root.join("seal.key");
    write_new_key_file(&inside).unwrap();
    let refused = SealKey::load(&inside, PlaceLocation::Folder(&root));
    assert!(matches!(
        refused,
        Err(PlaceError::Sealing(SealFault::KeyOnSamePlace))
    ));
    let deeper = root.join("a");
    fs::create_dir(&deeper).unwrap();
    let hidden = deeper.join("k");
    let _bytes = fs::copy(&inside, &hidden).unwrap();
    let through_dots = root.join("a").join("..").join("a").join("k");
    let refused = SealKey::load(&through_dots, PlaceLocation::Folder(&root));
    assert!(matches!(
        refused,
        Err(PlaceError::Sealing(SealFault::KeyOnSamePlace))
    ));
    link_refused(&root, &hidden, &base);
    let outside = base.join("outside.key");
    fs::write(
        &outside,
        format!("{KEY_FILE_HEADER}\n{}\n", "0f".repeat(32)),
    )
    .unwrap();
    assert!(SealKey::load(&outside, PlaceLocation::Folder(&root)).is_ok());
    let malformed = base.join("bad.key");
    fs::write(&malformed, "not a key").unwrap();
    assert!(matches!(
        SealKey::load(&malformed, PlaceLocation::Folder(&root)),
        Err(PlaceError::Sealing(SealFault::KeyMalformed))
    ));
}

/// A link outside the place that points to a key inside it is refused too.
fn link_refused(root: &Path, hidden: &Path, base: &Path) {
    #[cfg(unix)]
    {
        let link = base.join("link.key");
        std::os::unix::fs::symlink(hidden, &link).unwrap();
        let refused = SealKey::load(&link, PlaceLocation::Folder(root));
        assert!(matches!(
            refused,
            Err(PlaceError::Sealing(SealFault::KeyOnSamePlace))
        ));
    }
    let _unused = (root, hidden, base);
}

// covers: REQ-SEAL-004
#[test]
fn damage_and_a_wrong_key_are_refused_by_type() {
    let (maker, _base) = sealed("damage");
    let place = plain_place(&maker);
    let key = Key::new("d/a").unwrap();
    let _receipt = place.put_new(&key, &mut &b"some bytes"[..]).unwrap();
    let path = maker.inner.root.join("d").join("a");
    let mut raw = fs::read(&path).unwrap();
    let last = raw.len() - 1;
    raw[last] ^= 0x40;
    fs::remove_file(&path).unwrap();
    fs::write(&path, &raw).unwrap();
    assert!(matches!(
        place.plain_digest(&key),
        Err(PlaceError::Sealing(SealFault::Tampered))
    ));
    let second_view = FolderPlace::open(&maker.inner.root, FolderSetup::new(2)).unwrap();
    let wrong = SealedPlace::new(second_view, MemoryKeys::new().unwrap());
    let second = Key::new("d/b").unwrap();
    let _receipt = place.put_new(&second, &mut &b"more"[..]).unwrap();
    assert!(matches!(
        wrong.plain_digest(&second),
        Err(PlaceError::Sealing(SealFault::KeyUnknown))
    ));
    let old_key = SealKey::from_bytes([1; 32]);
    let third_view = FolderPlace::open(&maker.inner.root, FolderSetup::new(3)).unwrap();
    let reader = SealedPlace::read_only_legacy(third_view, old_key);
    assert!(matches!(
        reader.plain_digest(&second),
        Err(PlaceError::Sealing(SealFault::KeyUnknown))
    ));
}
