#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::cognitive_complexity,
    missing_docs
)]
//! Key escrow: a seal key sealed under a passphrase into a bundle, opened again only with that
//! passphrase; the bundle's key id read without it; a missing bundle, one of another key or one
//! inside the place refused by type; the passphrase never in an error.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_store::{
    ESCROW_FILE_HEADER, EscrowCost, Passphrase, PlaceError, PlaceLocation, SealFault, SealKey,
    check_escrow, escrow_key_id, open_escrow, restore_key_file, sha256_bytes, write_escrow,
    write_escrow_with, write_new_key_file,
};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A cheap derivation, so the tests stay quick; the format is the same at any cost.
const CHEAP: EscrowCost = EscrowCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

const PASSPHRASE: &str = "invented phrase for tests";

fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-escrow-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn passphrase(text: &str) -> Passphrase {
    Passphrase::new(text.to_owned()).unwrap()
}

fn new_key(path: &Path) -> SealKey {
    write_new_key_file(path).unwrap();
    SealKey::load(path, PlaceLocation::Remote).unwrap()
}

fn fault(result: Result<impl Sized, PlaceError>) -> SealFault {
    match result {
        Err(PlaceError::Sealing(fault)) => fault,
        Err(other) => panic!("not a sealing fault: {other}"),
        Ok(_) => panic!("not refused"),
    }
}

// covers: REQ-SEAL-005
#[test]
fn a_bundle_gives_back_its_key_and_writes_the_key_file_again() {
    let base = fresh_folder("round-trip");
    let key = new_key(&base.join("one.key"));
    let bundle = base.join("one.escrow");
    let sha256 = write_escrow_with(&key, &passphrase(PASSPHRASE), &bundle, CHEAP).unwrap();
    let text = fs::read_to_string(&bundle).unwrap();
    assert_eq!(sha256, sha256_bytes(text.as_bytes()));
    assert!(text.starts_with(ESCROW_FILE_HEADER));
    let original = fs::read_to_string(base.join("one.key")).unwrap();
    assert!(
        !text.contains(original.lines().nth(1).unwrap()),
        "the key is not in clear"
    );
    assert_eq!(escrow_key_id(&bundle).unwrap(), key.id());
    assert_eq!(open_escrow(&bundle, &passphrase(PASSPHRASE)).unwrap(), key);
    let again = base.join("again.key");
    let restored = restore_key_file(&bundle, &passphrase(PASSPHRASE), &again).unwrap();
    assert_eq!(restored, key);
    assert_eq!(fs::read_to_string(&again).unwrap(), original);
    // Never over a file, and never over the bundle itself.
    assert!(restore_key_file(&bundle, &passphrase(PASSPHRASE), &again).is_err());
    assert!(write_escrow_with(&key, &passphrase(PASSPHRASE), &bundle, CHEAP).is_err());
    // At the usual cost too.
    let usual = base.join("usual.escrow");
    let _sha256 = write_escrow(&key, &passphrase(PASSPHRASE), &usual).unwrap();
    assert_eq!(open_escrow(&usual, &passphrase(PASSPHRASE)).unwrap(), key);
    fs::remove_dir_all(&base).unwrap();
}

// covers: REQ-SEAL-006
#[test]
fn a_wrong_passphrase_or_a_changed_bundle_is_refused_and_never_named() {
    let base = fresh_folder("wrong");
    let key = new_key(&base.join("one.key"));
    let bundle = base.join("one.escrow");
    let _sha256 = write_escrow_with(&key, &passphrase(PASSPHRASE), &bundle, CHEAP).unwrap();
    let wrong = "another invented phrase";
    let refused = open_escrow(&bundle, &passphrase(wrong));
    let shown = match &refused {
        Err(error) => format!("{error} {error:?}"),
        Ok(_) => panic!("opened with a wrong passphrase"),
    };
    assert_eq!(fault(refused), SealFault::WrongPassphrase);
    assert!(shown.contains("wrong_passphrase"), "{shown}");
    assert!(
        !shown.contains(wrong) && !shown.contains(PASSPHRASE),
        "{shown}"
    );
    assert!(!format!("{:?}", passphrase(wrong)).contains(wrong));
    assert!(!base.join("never.key").exists());
    let restored = restore_key_file(&bundle, &passphrase(wrong), &base.join("never.key"));
    assert_eq!(fault(restored), SealFault::WrongPassphrase);
    assert!(!base.join("never.key").exists(), "nothing written");
    // A cost or salt changed in clear is refused like a wrong passphrase.
    let text = fs::read_to_string(&bundle).unwrap();
    let changed = base.join("changed.escrow");
    fs::write(
        &changed,
        text.replacen("argon2id 64 1 1", "argon2id 64 2 1", 1),
    )
    .unwrap();
    let opened = open_escrow(&changed, &passphrase(PASSPHRASE));
    assert_eq!(fault(opened), SealFault::WrongPassphrase);
    // Too short to seal a bundle; empty never read.
    let short = write_escrow_with(&key, &passphrase("short"), &base.join("s.escrow"), CHEAP);
    assert_eq!(fault(short), SealFault::PassphraseTooShort);
    assert_eq!(
        fault(Passphrase::new("\n".to_owned())),
        SealFault::PassphraseTooShort
    );
    fs::remove_dir_all(&base).unwrap();
}

// covers: REQ-SEAL-006
#[test]
fn a_bundle_missing_of_another_key_or_inside_the_place_is_refused_without_a_passphrase() {
    let base = fresh_folder("check");
    let root = base.join("place");
    fs::create_dir(&root).unwrap();
    let place = PlaceLocation::Folder(&root);
    let key = new_key(&base.join("one.key"));
    let other = new_key(&base.join("two.key"));
    let bundle = base.join("one.escrow");
    let _sha256 = write_escrow_with(&key, &passphrase(PASSPHRASE), &bundle, CHEAP).unwrap();
    check_escrow(&bundle, &key, place).unwrap();
    let mismatch = check_escrow(&bundle, &other, place);
    assert_eq!(fault(mismatch), SealFault::EscrowMismatch);
    let missing = check_escrow(&base.join("absent.escrow"), &key, place);
    assert_eq!(fault(missing), SealFault::EscrowMissing);
    let inside = root.join("one.escrow");
    let _bytes = fs::copy(&bundle, &inside).unwrap();
    assert_eq!(
        fault(check_escrow(&inside, &key, place)),
        SealFault::EscrowOnSamePlace
    );
    let malformed = base.join("bad.escrow");
    fs::write(&malformed, "not a bundle\n").unwrap();
    assert_eq!(fault(escrow_key_id(&malformed)), SealFault::EscrowMalformed);
    fs::remove_dir_all(&base).unwrap();
}
