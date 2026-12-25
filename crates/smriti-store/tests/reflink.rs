//! A clone on a file system that can share extents (XFS with reflink, Btrfs). The folder is
//! given by `SMRITI_REFLINK_DIR`, which must be on such a file system; without it the test is
//! not run.
//!
//! `SMRITI_REFLINK_DIR=/mnt/xfs cargo test -p smriti-store --test reflink -- --ignored`
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stderr,
    missing_docs
)]

use std::fs;
use std::path::PathBuf;

use smriti_store::{Capability, FolderPlace, FolderSetup, Key, Place, PlaceId};

// covers: REQ-STORE-013
#[test]
#[ignore = "needs a reflink file system in SMRITI_REFLINK_DIR"]
fn a_clone_succeeds_and_shares_on_a_reflink_file_system() {
    let base = PathBuf::from(std::env::var_os("SMRITI_REFLINK_DIR").expect("SMRITI_REFLINK_DIR"));
    let root = base.join("place");
    let view = base.join("view");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&view).unwrap();
    let place = FolderPlace::create(&root, PlaceId([9; 16]), FolderSetup::new(1)).unwrap();
    let probe = place.probe().unwrap();
    eprintln!("probe: {probe:?}");
    assert_eq!(probe.reflink, Capability::Yes);
    let key = Key::new("objects/a").unwrap();
    let content: Vec<u8> = (0..1_048_576_u32)
        .map(|n| n.to_le_bytes()[0] ^ 0x5a)
        .collect();
    let _receipt = place.put_new(&key, &mut content.as_slice()).unwrap();
    let destination = view.join("a");
    let cloned = place.clone_to(&key, &destination).unwrap();
    assert_eq!(cloned.size, 1_048_576);
    assert_eq!(fs::read(&destination).unwrap(), content);
    // Copy on write: changing the clone leaves the original as it was.
    fs::write(&destination, b"changed in the view").unwrap();
    let mut original = Vec::new();
    let _count = std::io::Read::read_to_end(&mut place.get(&key).unwrap(), &mut original).unwrap();
    assert_eq!(original, content);
    eprintln!("clone of {} bytes shared, then changed alone", cloned.size);
}
