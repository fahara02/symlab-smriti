//! S3-compatible places in the engine: an archive of two folder places and one sealed S3
//! place keeps verified copies at the bucket, fetches them through the seal, leaves no plain
//! byte in the bucket, and rebuilds its index from the places, from the bucket alone too. An
//! unsealed S3 place, plain HTTP to another host and a missing key variable are refused before
//! anything is sent. A sealed folder place's journal is read through its seal by the rebuild.
//!
//! The tests with a store run when `SMRITI_S3_ENDPOINT`, `SMRITI_S3_ACCESS` and
//! `SMRITI_S3_SECRET` are set (`scripts/s3-test.sh` starts a local server); otherwise they say
//! so and pass without one. The engine reads the keys from the variables named
//! `SMRITI_S3_ACCESS` and `SMRITI_S3_SECRET`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_core::{CopyState, ObjectId};
use smriti_engine::{
    Engine, EngineConfig, EngineError, PlaceSpec, S3Refusal, S3Spec, SystemHostClock, rebuild_index,
};
use smriti_layout::generator::{InventedChecker, TreeSpec, invented_config};
use smriti_layout::native;
use smriti_store::{
    Credentials, EscrowCost, Passphrase, Place, PlaceLocation, Prefix, S3Config, S3Place, S3Setup,
    SealKey, SystemWallClock, create_bucket,
};
use support::*;

/// The bucket these tests keep their places in, each under its own prefix.
const BUCKET: &str = "smriti-engine";
/// The variables the engine reads the keys from.
const ACCESS_VARIABLE: &str = "SMRITI_S3_ACCESS";
const SECRET_VARIABLE: &str = "SMRITI_S3_SECRET";

/// A cheap derivation for the escrow bundles of these tests.
const CHEAP: EscrowCost = EscrowCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

/// A new key file `<name>.key` in `work` and its escrow bundle `<name>.escrow`: an old
/// place key, which still makes an S3 place count as sealed.
fn key_and_escrow(work: &Path, name: &str) -> (PathBuf, PathBuf) {
    let key = work.join(format!("{name}.key"));
    smriti_store::write_new_key_file(&key).unwrap();
    let loaded = SealKey::load(&key, PlaceLocation::Remote).unwrap();
    let bundle = work.join(format!("{name}.escrow"));
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    smriti_store::write_escrow_with(&loaded, &passphrase, &bundle, CHEAP).unwrap();
    (key, bundle)
}

/// A small invented tree.
fn small_tree() -> TreeSpec {
    TreeSpec {
        seed: 17,
        files: 10,
        sources: 1,
        group_files_max: 5,
        anomalies: false,
    }
}

/// Place 3 of `config` made an S3 place at `s3`, its spool in `work`, sealed when `sealed`.
fn with_s3_place(config: &mut EngineConfig, work: &Path, s3: S3Spec, sealed: bool) {
    let mut spec = config.places[2].clone().with_s3(s3);
    spec.root = work.join("spool-3");
    if sealed {
        spec = spec.with_tenant_keys(work.join("home"));
    }
    config.places[2] = spec;
}

/// The S3 refusal that stopped the opening.
fn s3_refusal(config: &EngineConfig) -> S3Refusal {
    match Engine::open(config, Box::new(SystemHostClock::new())) {
        Err(EngineError::S3 { place: at, refusal }) => {
            assert_eq!(at, place(3));
            refusal
        }
        Err(other) => panic!("refused otherwise: {other}"),
        Ok(_engine) => panic!("opened"),
    }
}

// covers: REQ-ENGINE-019
#[test]
fn an_s3_place_unsealed_off_host_or_without_its_keys_is_refused_before_anything_is_sent() {
    let work = fresh_folder("s3-refused");
    let local = S3Spec::new(
        "http://127.0.0.1:9",
        "archive-1",
        "SMRITI_TEST_VARIABLE_NEVER_SET",
        "SMRITI_TEST_VARIABLE_NEVER_SET",
    );
    let mut config = three_places(&work);
    with_s3_place(&mut config, &work, local.clone(), false);
    assert_eq!(s3_refusal(&config), S3Refusal::NotSealed);
    assert_eq!(config.places[2].check_s3(), Err(S3Refusal::NotSealed));

    let mut config = three_places(&work);
    with_s3_place(&mut config, &work, local.clone(), false);
    let (key, bundle) = key_and_escrow(&work, "s3");
    config.places[2] = config.places[2]
        .clone()
        .with_seal_key(key)
        .with_seal_escrow(bundle);
    assert_eq!(
        config.places[2].check_s3(),
        Ok(()),
        "an old key with its escrow seals"
    );
    with_s3_place(&mut config, &work, local.clone(), true);
    let missing = S3Refusal::CredentialMissing("SMRITI_TEST_VARIABLE_NEVER_SET".to_owned());
    assert_eq!(s3_refusal(&config), missing);

    for (endpoint, refusal) in [
        ("https://store.example.net", S3Refusal::HttpsNotBuiltIn),
        ("http://store.example.net:9000", S3Refusal::PlainHttpOffHost),
    ] {
        let mut spec = local.clone();
        spec.endpoint = endpoint.to_owned();
        config.places[2].s3 = Some(spec);
        assert_eq!(s3_refusal(&config), refusal);
    }
    let mut removable = config.places[2].clone();
    removable.volume = Some(smriti_engine::VolumeSpec::new(smriti_store::ArchiveId(
        [5; 16],
    )));
    assert_eq!(removable.check_s3(), Err(S3Refusal::Removable));
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-018
#[test]
fn the_index_is_rebuilt_through_the_seal_from_a_sealed_folder_place_alone() {
    let work = fresh_folder("sealed-rebuild");
    let _kek = home_archive_key(&work);
    let (root, _summary) = tree(&work, "tree", small_tree());
    let mut config = three_places(&work);
    config.places[0] = config.places[0].clone().with_tenant_keys(work.join("home"));
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert!(adopted.offered > 0);
    let live = fs::read(engine.close().unwrap()).unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), live, "rebuilt from every place");
    let alone = rebuild_index(&config.places[..1], &config.settings).unwrap();
    assert_eq!(alone.bytes(), live, "rebuilt from the sealed place alone");
    fs::remove_dir_all(&work).unwrap();
}

/// The store's place configuration under a fresh prefix, the bucket made; none without a store.
fn store() -> Option<(S3Spec, S3Config)> {
    let endpoint = std::env::var("SMRITI_S3_ENDPOINT").ok()?;
    let credentials = Credentials {
        access_key: std::env::var(ACCESS_VARIABLE).ok()?,
        secret_key: std::env::var(SECRET_VARIABLE).ok()?,
    };
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let prefix = format!("engine-{}-{nanos}", std::process::id());
    let config = S3Config {
        endpoint: endpoint.clone(),
        region: "us-east-1".to_owned(),
        bucket: BUCKET.to_owned(),
        root: Prefix::new(&prefix).unwrap(),
        credentials,
    };
    create_bucket(&config, false, Arc::new(SystemWallClock)).unwrap();
    let spec =
        S3Spec::new(&endpoint, BUCKET, ACCESS_VARIABLE, SECRET_VARIABLE).with_prefix(&prefix);
    Some((spec, config))
}

/// Every byte of the object at `key` in the bucket, as stored.
fn raw(bucket: &S3Place, key: &smriti_store::Key) -> Vec<u8> {
    let mut bytes = Vec::new();
    bucket.get(key).unwrap().read_to_end(&mut bytes).unwrap();
    bytes
}

/// True when no 16-byte run of `plain` appears in `stored`.
fn no_plain_run(stored: &[u8], plain: &[u8]) -> bool {
    plain.len() < 16 || !stored.windows(16).any(|seen| seen == &plain[..16])
}

/// Asserts each object is verified at every place, reads back plain through the seal at the
/// S3 place, and lies in the bucket only sealed.
fn copies_are_sealed_at_the_bucket(engine: &Engine, work: &Path, bucket: &S3Place) {
    for object in engine.index().objects().collect::<Vec<ObjectId>>() {
        let record = engine.record(object).unwrap().unwrap();
        for n in 1..=3 {
            assert!(
                matches!(record.copy_at(place(n)), Some(CopyState::Verified { .. })),
                "{object:?} verified at {n}"
            );
        }
        assert_eq!(
            copy_hash(engine.copies(place(3)).unwrap(), object),
            Some(object)
        );
        let key = native::content_key(&smriti_layout::ObjectId(object.0)).unwrap();
        let stored = raw(bucket, &key);
        let plain = fs::read(content_path(&work.join("place-1"), object)).unwrap();
        assert_ne!(stored, plain, "the bucket holds no plain copy");
        assert!(no_plain_run(&stored, &plain), "no plain run in the bucket");
    }
}

// covers: REQ-ENGINE-017, REQ-ENGINE-018
#[test]
fn a_sealed_s3_place_keeps_verified_sealed_copies_and_the_index_is_rebuilt_from_it() {
    let Some((s3, store_config)) = store() else {
        eprintln!("no S3 store configured (SMRITI_S3_ENDPOINT): skipped");
        return;
    };
    let work = fresh_folder("s3-place");
    let _kek = home_archive_key(&work);
    let (root, _summary) = tree(&work, "tree", small_tree());
    let mut config = three_places(&work);
    with_s3_place(&mut config, &work, s3, true);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    assert!(
        engine.place(place(3)).is_none(),
        "an S3 place has no folder"
    );
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert!(adopted.offered > 0);
    let spool = work.join("bucket-reader");
    fs::create_dir_all(&spool).unwrap();
    let bucket = S3Place::open(&store_config, S3Setup::new(9, spool)).unwrap();
    copies_are_sealed_at_the_bucket(&engine, &work, &bucket);
    let live = fs::read(engine.close().unwrap()).unwrap();

    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), live, "rebuilt from every place");
    let s3_alone: Vec<PlaceSpec> = vec![config.places[2].clone()];
    let alone = rebuild_index(&s3_alone, &config.settings).unwrap();
    assert_eq!(alone.bytes(), live, "rebuilt from the S3 place alone");

    // Opened again: the bucket is the same place, its copies still known.
    let engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    assert_eq!(fs::read(engine.close().unwrap()).unwrap(), live);
    fs::remove_dir_all(&work).unwrap();
}
