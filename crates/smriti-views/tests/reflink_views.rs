//! A view on a file system that shares extents (XFS with reflink, Btrfs), in
//! `SMRITI_REFLINK_DIR`; without it the test is not run.
//!
//! `SMRITI_REFLINK_DIR=/mnt/xfs cargo test -p smriti-views --test reflink_views -- --ignored`
#![allow(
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

mod support;

use std::fs;
use std::path::PathBuf;

use smriti_core::{Correction, PlaceId};
use smriti_store::{Capability, Place};
use smriti_views::{
    CURRENT_LINK, CopyPermission, LockOwner, LockTiming, NamingRule, ShareLock, ViewSource,
    ViewSpec, rebuild_view,
};
use support::{archive, fresh_folder_in, offer};

// covers: REQ-VIEW-009
#[test]
#[ignore = "needs a reflink file system in SMRITI_REFLINK_DIR"]
fn a_view_of_reflinks_hides_the_retired_and_never_changes_the_original() {
    let base = PathBuf::from(std::env::var_os("SMRITI_REFLINK_DIR").expect("SMRITI_REFLINK_DIR"));
    let work = fresh_folder_in(&base, "reflink-view");
    let (mut engine, _config) = archive(&work);
    let first = offer(
        &mut engine,
        &work,
        "lot-1/reading-a",
        &vec![0x5a; 1_048_576],
    );
    let second = offer(
        &mut engine,
        &work,
        "lot-1/reading-b",
        &vec![0xa5; 1_048_576],
    );
    let correction = Correction {
        retired: first,
        by: second,
        who: "keeper-one".to_owned(),
        why: "reading b replaces reading a".to_owned(),
    };
    engine.correct(correction).unwrap();
    let place_id = PlaceId([0x70, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
    let place = engine.place(place_id).unwrap();
    assert_eq!(place.probe().unwrap().reflink, Capability::Yes);
    let root = work.join("views");
    fs::create_dir_all(&root).unwrap();
    let owner = LockOwner {
        host: "host-a".to_owned(),
        run: "run-1".to_owned(),
    };
    let clock = Box::new(smriti_engine::SystemHostClock::new());
    let mut lock = ShareLock::new(&root, owner, LockTiming::default(), clock).unwrap();
    lock.acquire().unwrap();
    let spec = ViewSpec {
        root: &root,
        naming: NamingRule::OriginalNames,
        copying: CopyPermission::ReflinkOnly,
        labels: None,
    };
    let source = ViewSource {
        place,
        index: engine.index(),
        head: None,
    };
    let report = rebuild_view(&spec, &source, &mut lock).unwrap();
    eprintln!("{report:?}");
    assert_eq!((report.shown, report.cloned, report.copied), (1, 1, 0));
    assert_eq!(report.retired_hidden, 1);
    let shown = root.join(CURRENT_LINK).join("lot-1/reading-b");
    assert!(!root.join(CURRENT_LINK).join("lot-1/reading-a").exists());
    fs::write(&shown, b"changed in the view").unwrap();
    let key = smriti_layout::native::content_key(&smriti_layout::ObjectId(second.0)).unwrap();
    let mut original = Vec::new();
    std::io::Read::read_to_end(&mut place.get(&key).unwrap(), &mut original).unwrap();
    assert_eq!(original, vec![0xa5; 1_048_576]);
}
