#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity
)]
//! The S3-compatible place against the contract every place must pass, on a real store: plain,
//! with legal holds, and sealed; then what only an object store has: object lock, the probe,
//! the listing order, signatures.
//!
//! Runs when `SMRITI_S3_ENDPOINT`, `SMRITI_S3_ACCESS` and `SMRITI_S3_SECRET` are set (see
//! `scripts/s3-test.sh`, which starts a local MinIO server); otherwise each test says so and
//! passes without a store.

use std::fs;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use smriti_store::contract::{self, CloneOutcome, ContractSetup, PlaceMaker};
use smriti_store::contract_sealing::SealedMaker;
use smriti_store::{
    Capability, Credentials, Key, Place, PlaceError, PlaceId, PlaceLocation, Prefix, Refusal,
    RemoteFault, RetentionMode, S3Config, S3Place, S3Setup, SealKey, StoreLock, SystemWallClock,
    create_bucket, write_new_key_file,
};

static NEXT: AtomicU32 = AtomicU32::new(0);

const PLAIN_BUCKET: &str = "smriti-plain";
const LOCK_BUCKET: &str = "smriti-locked";

fn unique(label: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    format!("{label}-{}-{nanos}-{number}", std::process::id())
}

/// The store's configuration for `bucket` under a fresh root, or `None` without a store.
fn config(bucket: &str, label: &str) -> Option<S3Config> {
    let endpoint = std::env::var("SMRITI_S3_ENDPOINT").ok()?;
    let config = S3Config {
        endpoint,
        region: "us-east-1".to_owned(),
        bucket: bucket.to_owned(),
        root: Prefix::new(&unique(label)).unwrap(),
        credentials: Credentials {
            access_key: std::env::var("SMRITI_S3_ACCESS").ok()?,
            secret_key: std::env::var("SMRITI_S3_SECRET").ok()?,
        },
    };
    let lock = bucket == LOCK_BUCKET;
    create_bucket(&config, lock, Arc::new(SystemWallClock)).unwrap();
    Some(config)
}

fn spool() -> PathBuf {
    let path = std::env::temp_dir().join(unique("spool"));
    fs::create_dir_all(&path).unwrap();
    path
}

struct S3Maker {
    config: S3Config,
    spool: PathBuf,
    lock: StoreLock,
    view: PathBuf,
}

impl S3Maker {
    fn new(config: S3Config, lock: StoreLock) -> S3Maker {
        S3Maker {
            config,
            spool: spool(),
            lock,
            view: spool(),
        }
    }
}

impl PlaceMaker for S3Maker {
    type Made = S3Place;

    fn open(&self, setup: ContractSetup) -> Result<S3Place, PlaceError> {
        let mut s3_setup = S3Setup::new(setup.instance, self.spool.clone());
        s3_setup.clock = setup.clock;
        s3_setup.faults = Arc::new(setup.faults);
        s3_setup.lock = self.lock;
        match S3Place::open(&self.config, s3_setup.clone()) {
            Err(PlaceError::NotAPlace) => S3Place::create(&self.config, PlaceId([8; 16]), s3_setup),
            other => other,
        }
    }

    fn view_folder(&self) -> PathBuf {
        self.view.clone()
    }
}

fn whole_contract(maker: &impl PlaceMaker) {
    contract::create_only(maker).unwrap();
    contract::read_back(maker).unwrap();
    contract::crash_points(maker).unwrap();
    contract::fsync_failure(maker).unwrap();
    contract::hold_and_remove(maker).unwrap();
    contract::hold_unknown_after_restart(maker).unwrap();
    assert_eq!(
        contract::clone_or_refuse(maker).unwrap(),
        CloneOutcome::Refused
    );
    contract::listing(maker).unwrap();
}

macro_rules! store_or_skip {
    ($bucket:expr, $label:expr) => {
        match config($bucket, $label) {
            Some(config) => config,
            None => {
                eprintln!("no S3 store configured (SMRITI_S3_ENDPOINT): skipped");
                return;
            }
        }
    };
}

// covers: REQ-S3-001, REQ-S3-002
#[test]
fn the_s3_place_passes_the_whole_contract() {
    let config = store_or_skip!(PLAIN_BUCKET, "contract");
    whole_contract(&S3Maker::new(config, StoreLock::Off));
}

// covers: REQ-S3-004
#[test]
fn the_s3_place_with_legal_holds_passes_the_whole_contract() {
    let config = store_or_skip!(LOCK_BUCKET, "legal");
    whole_contract(&S3Maker::new(config, StoreLock::LegalHold));
}

// covers: REQ-SEAL-001
#[test]
fn the_sealed_s3_place_passes_the_whole_contract() {
    let config = store_or_skip!(PLAIN_BUCKET, "sealed");
    let key_file = spool().join("seal.key");
    write_new_key_file(&key_file).unwrap();
    let key = SealKey::load(&key_file, PlaceLocation::Remote).unwrap();
    let maker = SealedMaker {
        inner: S3Maker::new(config, StoreLock::Off),
        key,
    };
    whole_contract(&maker);
}

fn open_with(maker: &S3Maker, instance: u64) -> S3Place {
    maker
        .open(ContractSetup {
            clock: Arc::default(),
            faults: smriti_store::FaultAt::default(),
            instance,
        })
        .unwrap()
}

// covers: REQ-S3-004
#[test]
fn a_retention_lock_refuses_removal_even_after_a_restart_until_it_passes() {
    let config = store_or_skip!(LOCK_BUCKET, "retention");
    let lock = StoreLock::Retention {
        mode: RetentionMode::Governance,
        margin: Duration::from_secs(1),
    };
    let maker = S3Maker::new(config, lock);
    let place = open_with(&maker, 1);
    let key = Key::new("r/a").unwrap();
    let _receipt = place.put_new(&key, &mut &b"kept by the store"[..]).unwrap();
    let _ticket = place.hold(&key, Duration::from_secs(2)).unwrap();
    let far = |place: &S3Place| place.now().plus(Duration::from_secs(3_600));
    let held = place.remove(&key, far(&place));
    assert!(
        matches!(held, Err(PlaceError::Refused(Refusal::Held))),
        "{held:?}"
    );
    drop(place);
    let restarted = open_with(&maker, 2);
    let locked = restarted.remove(&key, far(&restarted));
    assert!(
        matches!(locked, Err(PlaceError::Refused(Refusal::LockedAtStore))),
        "{locked:?}"
    );
    assert!(restarted.head(&key).is_ok(), "the object is still there");
    std::thread::sleep(Duration::from_secs(6));
    let removed = restarted.remove(&key, far(&restarted));
    assert!(
        matches!(removed, Ok(smriti_store::Removed::Done)),
        "{removed:?}"
    );
    assert!(matches!(restarted.head(&key), Err(PlaceError::NotFound(_))));
}

// covers: REQ-S3-004
#[test]
fn a_legal_hold_of_another_instance_refuses_removal() {
    let config = store_or_skip!(LOCK_BUCKET, "legal-restart");
    let maker = S3Maker::new(config, StoreLock::LegalHold);
    let place = open_with(&maker, 1);
    let key = Key::new("l/a").unwrap();
    let _receipt = place.put_new(&key, &mut &b"legal"[..]).unwrap();
    let _ticket = place.hold(&key, Duration::from_nanos(1)).unwrap();
    drop(place);
    let restarted = open_with(&maker, 2);
    let later = restarted.now().plus(Duration::from_secs(60));
    let locked = restarted.remove(&key, later);
    assert!(
        matches!(locked, Err(PlaceError::Refused(Refusal::LockedAtStore))),
        "{locked:?}"
    );
}

// covers: REQ-S3-005
#[test]
fn the_probe_tells_what_each_bucket_can_do() {
    let plain = store_or_skip!(PLAIN_BUCKET, "probe");
    let locked = config(LOCK_BUCKET, "probe").unwrap();
    let plain_place = open_with(&S3Maker::new(plain, StoreLock::Off), 1);
    let found = plain_place.probe_store().unwrap();
    eprintln!("plain bucket: {found:?}");
    assert_eq!(found.conditional_create, Capability::Yes);
    assert_eq!(found.object_lock, Capability::No);
    assert_eq!(found.versioning, Capability::No);
    let locked_place = open_with(&S3Maker::new(locked, StoreLock::Off), 1);
    let found = locked_place.probe_store().unwrap();
    eprintln!("lock bucket: {found:?}");
    assert_eq!(found.conditional_create, Capability::Yes);
    assert_eq!(found.object_lock, Capability::Yes);
    assert_eq!(found.versioning, Capability::Yes);
    let capabilities = plain_place.probe().unwrap();
    eprintln!("probe: {capabilities:?}");
    assert_eq!(capabilities.fsync_cost.samples, 4);
    assert_eq!(capabilities.reflink, Capability::No);
}

// covers: REQ-S3-003
#[test]
fn the_listing_is_in_component_order_not_the_stores_byte_order() {
    let config = store_or_skip!(PLAIN_BUCKET, "order");
    let place = open_with(&S3Maker::new(config, StoreLock::Off), 1);
    for name in ["o/a-b/x", "o/a/c", "o/a+/y", "o/a/b/z", "o/a"] {
        let _receipt = place
            .put_new(&Key::new(name).unwrap(), &mut &b"x"[..])
            .unwrap();
    }
    let mut seen = Vec::new();
    let _end = place
        .list(&Prefix::new("o").unwrap(), &mut |listed| {
            seen.push(listed.key.as_str().to_owned());
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(seen, ["o/a", "o/a/b/z", "o/a/c", "o/a+/y", "o/a-b/x"]);
}

// covers: REQ-S3-006
#[test]
fn a_wrong_secret_is_a_typed_refusal() {
    let mut config = store_or_skip!(PLAIN_BUCKET, "secret");
    config.credentials.secret_key.push('x');
    let result = S3Place::open(&config, S3Setup::new(1, spool()));
    assert!(
        matches!(
            result,
            Err(PlaceError::Remote(RemoteFault::Status { status: 403, .. }))
        ),
        "{:?}",
        result.err()
    );
}

// covers: REQ-S3-001
#[test]
fn a_place_is_known_by_its_id_and_cannot_be_made_twice() {
    let config = store_or_skip!(PLAIN_BUCKET, "id");
    let fresh = S3Place::open(&config, S3Setup::new(1, spool()));
    assert!(matches!(fresh, Err(PlaceError::NotAPlace)));
    let id = PlaceId([0x42; 16]);
    let _made = S3Place::create(&config, id, S3Setup::new(2, spool())).unwrap();
    assert_eq!(
        S3Place::open(&config, S3Setup::new(3, spool()))
            .unwrap()
            .id(),
        id
    );
    assert!(S3Place::create(&config, id, S3Setup::new(4, spool())).is_err());
}
