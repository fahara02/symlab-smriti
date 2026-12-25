#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic
)]
//! The native layout on an S3-compatible place: the object names in the bucket are the OCFL
//! paths (extension 0004), deterministic from the object's SHA-256, and an object laid out
//! there is read back whole. Runs when `SMRITI_S3_ENDPOINT` is set (`scripts/s3-test.sh`).

use std::ops::ControlFlow;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use smriti_layout::ObjectId;
use smriti_layout::native::manifest::ObjectManifest;
use smriti_layout::native::{self, ObjectState};
use smriti_store::{
    Credentials, Place, PlaceId, Prefix, S3Config, S3Place, S3Setup, SystemWallClock,
    create_bucket, sha256_bytes,
};

/// A fresh place on the store, or `None` without one.
fn s3_place() -> Option<S3Place> {
    let endpoint = std::env::var("SMRITI_S3_ENDPOINT").ok()?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let config = S3Config {
        endpoint,
        region: "us-east-1".to_owned(),
        bucket: "smriti-layout".to_owned(),
        root: Prefix::new(&format!("layout-{nanos}")).unwrap(),
        credentials: Credentials {
            access_key: std::env::var("SMRITI_S3_ACCESS").unwrap(),
            secret_key: std::env::var("SMRITI_S3_SECRET").unwrap(),
        },
    };
    create_bucket(&config, false, Arc::new(SystemWallClock)).unwrap();
    let spool = std::env::temp_dir().join(format!("layout-spool-{nanos}"));
    std::fs::create_dir_all(&spool).unwrap();
    Some(S3Place::create(&config, PlaceId([5; 16]), S3Setup::new(1, spool)).unwrap())
}

// covers: REQ-S3-007
#[test]
fn ocfl_paths_are_the_object_names_in_the_bucket() {
    let Some(place) = s3_place() else {
        eprintln!("no S3 store configured (SMRITI_S3_ENDPOINT): skipped");
        return;
    };
    native::init(&place).unwrap();
    let content = b"an object laid out on an object store";
    let manifest = ObjectManifest {
        id: ObjectId(sha256_bytes(content)),
        size: u64::try_from(content.len()).unwrap(),
        origin: "s3-test".to_owned(),
        derived_from: None,
        foreign: Vec::new(),
        names: vec!["one.dat".to_owned()],
    };
    let _receipt = native::put_object(&place, &manifest, &mut &content[..]).unwrap();
    let state = native::read_object(&place, &manifest.id).unwrap();
    assert_eq!(state, ObjectState::Committed(manifest.clone()));
    let content_key = native::content_key(&manifest.id).unwrap();
    let folder = native::object_folder(&manifest.id);
    assert_eq!(content_key.as_str(), format!("{folder}/content"));
    let mut keys = Vec::new();
    let _end = place
        .list(&Prefix::new(&folder).unwrap(), &mut |listed| {
            keys.push(listed.key.as_str().to_owned());
            ControlFlow::Continue(())
        })
        .unwrap();
    assert!(keys.contains(&content_key.as_str().to_owned()), "{keys:?}");
    assert_eq!(keys.len(), 4, "{keys:?}");
}
