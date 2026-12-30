//! Shared by the engine's tests: fresh folders, three invented places on three devices at two
//! sites, an invented tree, and a fingerprint of a tree.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_core::{DomainId, ObjectId, PlaceId, SettingsDraft};
use smriti_engine::{EngineConfig, EscrowRequest, PlaceSpec, TenantName};
use smriti_layout::generator::{TreeSpec, TreeSummary, generate_tree};
use smriti_layout::native;
use smriti_store::{EscrowCost, Passphrase, Place, sha256_of};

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
        "smriti-engine-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

/// The UUID of invented place `n`.
pub fn place(n: u8) -> PlaceId {
    let mut bytes = [0_u8; 16];
    bytes[0] = 0x70;
    bytes[3] = n;
    bytes[15] = n;
    PlaceId(bytes)
}

/// The engine's own UUID.
pub fn writer() -> PlaceId {
    let mut bytes = [0_u8; 16];
    bytes[0] = 0x77;
    bytes[15] = 1;
    PlaceId(bytes)
}

/// Site `site`, device `device`, volume `device`: sites from 100, devices from 200, volumes
/// from 300.
pub fn nodes(site: u32, device: u32) -> (DomainId, DomainId, DomainId) {
    (
        DomainId(100 + site),
        DomainId(200 + device),
        DomainId(300 + device),
    )
}

/// Places 1 and 2 at site 1 on devices 1 and 2; place 3 at site 2 on device 3. Removing a copy
/// from place 1 or 2 has its two witnesses; from place 3 too.
pub fn three_places(work: &Path) -> EngineConfig {
    let spec = |n: u8, site, device| {
        PlaceSpec::new(
            work.join(format!("place-{n}")),
            place(n),
            nodes(site, device),
        )
    };
    EngineConfig {
        home: work.join("home"),
        settings: SettingsDraft::new(writer()),
        places: vec![spec(1, 1, 1), spec(2, 1, 2), spec(3, 2, 3)],
    }
}

/// An invented tree of `files` files in a fresh folder below `work`.
pub fn tree(work: &Path, label: &str, spec: TreeSpec) -> (PathBuf, TreeSummary) {
    let root = work.join(label);
    fs::create_dir_all(&root).unwrap();
    let summary = generate_tree(&root, &spec).unwrap();
    (root, summary)
}

/// A tree spec with no anomalies.
pub fn plain(seed: u64, files: u32) -> TreeSpec {
    TreeSpec {
        seed,
        files,
        sources: 2,
        group_files_max: 8,
        anomalies: false,
    }
}

/// The SHA-256 of the copy of `object` at `place`, or none when it has no bytes there.
pub fn copy_hash(place: &dyn Place, object: ObjectId) -> Option<ObjectId> {
    let key = native::content_key(&smriti_layout::ObjectId(object.0)).unwrap();
    let mut reader = place.get(&key).ok()?;
    Some(ObjectId(sha256_of(&mut reader, 65_536).unwrap().1))
}

/// The path of the bytes of `object` below the place folder `root`.
pub fn content_path(root: &Path, object: ObjectId) -> PathBuf {
    let key = native::content_key(&smriti_layout::ObjectId(object.0)).unwrap();
    let mut path = root.to_path_buf();
    path.extend(key.components());
    path
}

/// Every path below `root` with its size and modification time, sorted; walked with a list.
pub fn fingerprint(root: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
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
            found.push((path, metadata.len(), metadata.modified().ok()));
        }
    }
    found.sort();
    found
}

/// The archive's own key-encryption key made in `work/home` and escrowed (at a cheap cost) in
/// `work/archive-key.escrow`, so places sealed with the home's data keys open.
pub fn home_archive_key(work: &Path) -> [u8; 8] {
    let home = work.join("home");
    let archive = TenantName::archive();
    let kek = smriti_engine::new_tenant_key(&home, &archive, 1).unwrap();
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    let bundle = work.join("archive-key.escrow");
    let request = EscrowRequest {
        passphrase: &passphrase,
        bundle: &bundle,
        cost: EscrowCost {
            memory_kib: 64,
            passes: 1,
            lanes: 1,
        },
    };
    let _escrowed = smriti_engine::escrow_tenant_key(&home, &archive, &request, 2).unwrap();
    kek
}
