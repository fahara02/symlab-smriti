//! Shared by the views' tests: fresh folders and a clock set by hand, forwards or back.

#![allow(
    dead_code,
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

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_engine::HostClock;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh, empty folder under `SMRITI_TEST_ROOT` (default: the system's temporary folder).
pub fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    fresh_folder_in(&base, label)
}

/// A fresh, empty folder under `base`.
pub fn fresh_folder_in(base: &std::path::Path, label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-views-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

/// A local clock set by hand; copies share one moment.
#[derive(Clone, Debug, Default)]
pub struct HandClock(Arc<AtomicU64>);

impl HandClock {
    pub fn at(ms: u64) -> HandClock {
        HandClock(Arc::new(AtomicU64::new(ms)))
    }

    pub fn set(&self, ms: u64) {
        self.0.store(ms, Ordering::SeqCst);
    }

    pub fn advance(&self, ms: u64) {
        self.0.fetch_add(ms, Ordering::SeqCst);
    }
}

impl HostClock for HandClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// An archive of three invented places below `work`, opened.
pub fn archive(work: &std::path::Path) -> (smriti_engine::Engine, smriti_engine::EngineConfig) {
    use smriti_core::{DomainId, PlaceId, SettingsDraft};
    use smriti_engine::{EngineConfig, PlaceSpec};
    let id = |n: u8| PlaceId([0x70, 0, 0, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, n]);
    let spec = |n: u8, site: u32, device: u32| {
        let nodes = (
            DomainId(100 + site),
            DomainId(200 + device),
            DomainId(300 + device),
        );
        PlaceSpec::new(work.join(format!("place-{n}")), id(n), nodes)
    };
    let config = EngineConfig {
        home: work.join("home"),
        settings: SettingsDraft::new(PlaceId([0x77, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1])),
        places: vec![spec(1, 1, 1), spec(2, 1, 2), spec(3, 2, 3)],
    };
    let clock = Box::new(smriti_engine::SystemHostClock::new());
    (smriti_engine::Engine::open(&config, clock).unwrap(), config)
}

/// Offers invented bytes named `name` (its original path) and runs; the object's id.
pub fn offer(
    engine: &mut smriti_engine::Engine,
    work: &std::path::Path,
    name: &str,
    bytes: &[u8],
) -> smriti_core::ObjectId {
    use smriti_layout::native::manifest::ObjectManifest;
    let folder = work.join("incoming");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name.replace('/', "_"));
    fs::write(&path, bytes).unwrap();
    let id = smriti_store::sha256_bytes(bytes);
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(id),
        size: u64::try_from(bytes.len()).unwrap(),
        origin: "incoming".to_owned(),
        names: vec![name.to_owned()],
        ..ObjectManifest::default()
    };
    engine
        .offer(smriti_engine::Offer { path, manifest })
        .unwrap();
    engine.run_until_idle().unwrap();
    smriti_core::ObjectId(id)
}
