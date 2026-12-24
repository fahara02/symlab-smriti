//! Shared helpers for the layout tests: fresh folders and a fingerprint of a tree.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_store::{FolderPlace, FolderSetup, PlaceId};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh, empty folder under `SMRITI_TEST_ROOT` (default: the system's temporary folder).
pub fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-layout-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

/// A new folder place in a fresh folder.
pub fn fresh_place(label: &str) -> FolderPlace {
    let root = fresh_folder(label);
    FolderPlace::create(&root, PlaceId([8; 16]), FolderSetup::new(1)).unwrap()
}

/// Every path below `root` with its size and modification time, sorted: walked with a list,
/// not recursion, and following no links.
pub fn fingerprint(root: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>, bool)> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            let metadata = fs::symlink_metadata(entry.path()).unwrap();
            if metadata.is_dir() {
                folders.push(entry.path());
            }
            let path = entry.path().strip_prefix(root).unwrap().to_path_buf();
            found.push((
                path,
                metadata.len(),
                metadata.modified().ok(),
                metadata.is_dir(),
            ));
        }
    }
    found.sort();
    found
}
