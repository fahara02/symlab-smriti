//! The engine with a removable volume: attached when the host says it is mounted, recognised
//! and checked without writing before anything waiting for it runs, detached to away (never
//! missing), edited while away and found out, never written while unknown, and warned about
//! when it grows old.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::print_stderr,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use smriti_core::{CopyState, ObjectId, SettingsDraft};
use smriti_engine::{
    Engine, EngineConfig, EngineError, ManualHostClock, PlaceSpec, RENEWAL_AGE_DEFAULT_MS,
    VolumeEvent, VolumeSpec,
};
use smriti_layout::generator::{InventedChecker, invented_config};
use smriti_layout::native;
use smriti_store::{
    ArchiveId, FolderSetup, Key, Recognition, RemovablePlace, VolumeLabel, read_manifest,
};
use support::*;

const DAY_MS: u64 = 86_400_000;
const START_MS: u64 = 1_800_000_000_000;
const ARCHIVE: ArchiveId = ArchiveId([0x5a; 16]);
const VOLUME: u8 = 4;

/// Two folder places at two sites, and a removable volume at a third, mounted at `work/disk`.
fn config_with_volume(work: &Path) -> (EngineConfig, PathBuf) {
    let disk = work.join("disk");
    fs::create_dir_all(&disk).unwrap();
    let folder = |n: u8, site| {
        PlaceSpec::new(
            work.join(format!("place-{n}")),
            place(n),
            nodes(site, n.into()),
        )
    };
    let volume = PlaceSpec::removable(
        disk.clone(),
        place(VOLUME),
        nodes(3, VOLUME.into()),
        VolumeSpec::new(ARCHIVE),
    );
    let config = EngineConfig {
        home: work.join("home"),
        settings: SettingsDraft::new(writer()),
        places: vec![folder(1, 1), folder(2, 2), volume],
    };
    (config, disk)
}

fn state_at(engine: &Engine, object: ObjectId, n: u8) -> Option<CopyState> {
    engine.record(object).unwrap().unwrap().copy_at(place(n))
}

fn verified_at(engine: &Engine, object: ObjectId, n: u8) -> bool {
    matches!(
        state_at(engine, object, n),
        Some(CopyState::Verified { .. })
    )
}

/// Moves time on two hours at a time and runs, until every object is verified at the volume.
fn drive_until_written(engine: &mut Engine, clock: &ManualHostClock) {
    for _round in 0..24 {
        let objects: Vec<ObjectId> = engine.index().objects().collect();
        if objects
            .iter()
            .all(|object| verified_at(engine, *object, VOLUME))
        {
            return;
        }
        clock.advance(2 * 3_600_000);
        engine.run_until_idle().unwrap();
    }
    panic!("not written at the volume: {:?}", engine.report());
}

fn events(engine: &mut Engine) -> Vec<VolumeEvent> {
    engine.take_volume_events().0
}

/// Opens an engine with an adopted tree and a labelled volume holding a copy of everything.
fn engine_with_written_volume(label: &str) -> (PathBuf, PathBuf, ManualHostClock, Engine) {
    let work = fresh_folder(label);
    let (root, _) = tree(&work, "tree", plain(21, 8));
    let (config, disk) = config_with_volume(&work);
    let clock = ManualHostClock::new(START_MS);
    let mut engine = Engine::open(&config, Box::new(clock.clone())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let found = engine.label_volume(&disk, place(VOLUME)).unwrap();
    assert!(matches!(found, Recognition::Ours { .. }), "{found:?}");
    drive_until_written(&mut engine, &clock);
    (work, disk, clock, engine)
}

fn content_key(object: ObjectId) -> Key {
    native::content_key(&smriti_layout::ObjectId(object.0)).unwrap()
}

// covers: REQ-VOLUME-006
#[test]
fn a_volume_is_attached_detached_to_away_and_attached_again() {
    let (work, disk, clock, mut engine) = engine_with_written_volume("cycle");
    let all: Vec<ObjectId> = engine.index().objects().collect();
    assert_eq!(all.len(), 8);
    let seen = events(&mut engine);
    let kinds: Vec<&str> = seen
        .iter()
        .map(|event| match event {
            VolumeEvent::Recognised(_) => "recognised",
            VolumeEvent::Checked(_) => "checked",
            VolumeEvent::Attached(_) => "attached",
            VolumeEvent::Detached(_) => "detached",
            VolumeEvent::RenewalDue(_) => "renewal",
            VolumeEvent::CheckedOutTooLong { .. } => "checked out too long",
        })
        .collect();
    assert_eq!(kinds, ["recognised", "checked", "attached"]);

    engine.detach_volume(place(VOLUME)).unwrap();
    assert_eq!(events(&mut engine), [VolumeEvent::Detached(place(VOLUME))]);
    assert!(engine.place(place(VOLUME)).is_none());
    let manifest_before = read_manifest(&disk).unwrap();
    // Away past every check: the copies stay as last seen, never missing, and nothing is
    // written to the volume.
    clock.advance(40 * DAY_MS);
    engine.run_until_idle().unwrap();
    for object in &all {
        assert!(verified_at(&engine, *object, VOLUME), "{object:?}");
    }
    assert_eq!(read_manifest(&disk).unwrap(), manifest_before);

    let found = engine.attach_volume(&disk).unwrap();
    assert!(found.is_ours(), "{found:?}");
    let check = engine.volume_check(place(VOLUME)).unwrap();
    assert_eq!(
        (check.intact, check.damaged.len(), check.missing.len()),
        (8, 0, 0)
    );
    assert!(matches!(
        engine.attach_volume(&disk),
        Err(EngineError::VolumeAttached(_))
    ));
    drive_until_written(&mut engine, &clock);
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-009
#[test]
fn a_volume_edited_while_away_is_found_out_and_its_copies_checked() {
    let (work, disk, clock, mut engine) = engine_with_written_volume("edited");
    let all: Vec<ObjectId> = engine.index().objects().collect();
    let (gone, changed, kept) = (all[1], all[4], all[6]);
    let read_before = |engine: &Engine, object| match state_at(engine, object, VOLUME) {
        Some(CopyState::Verified { at }) => at,
        other => panic!("{other:?}"),
    };
    let earlier = [read_before(&engine, gone), read_before(&engine, changed)];
    engine.detach_volume(place(VOLUME)).unwrap();
    fs::remove_file(content_path(&disk, gone)).unwrap();
    let changed_path = content_path(&disk, changed);
    let mut bytes = fs::read(&changed_path).unwrap();
    bytes[0] ^= 0xff;
    fs::write(&changed_path, &bytes).unwrap();
    fs::write(disk.join("stray-note"), b"written by hand while away").unwrap();

    let found = engine.attach_volume(&disk).unwrap();
    let Recognition::OursWithDifferences {
        missing,
        extra,
        changed: differs,
        ..
    } = &found
    else {
        panic!("{found:?}");
    };
    assert_eq!(missing, &[content_key(gone)]);
    assert_eq!(differs, &[content_key(changed)]);
    assert_eq!(extra, &[Key::new("stray-note").unwrap()]);
    let check = engine.volume_check(place(VOLUME)).unwrap().clone();
    assert_eq!(check.missing, [gone]);
    assert_eq!(check.damaged, [changed]);
    assert_eq!(check.intact, 6);
    assert!(!engine.copy_doubted(place(VOLUME), kept));

    // The archive was asked to check every copy there on attach: without any time passing,
    // its own checks recorded the damage and the loss, set the damaged bytes aside, wrote both
    // copies again, and the doubt was lifted.
    for (object, before) in [gone, changed].into_iter().zip(earlier) {
        assert!(!engine.copy_doubted(place(VOLUME), object), "{object:?}");
        let volume = engine.place(place(VOLUME)).unwrap();
        assert_eq!(copy_hash(volume, object), Some(object));
        let state = state_at(&engine, object, VOLUME);
        assert!(
            matches!(state, Some(CopyState::Verified { at }) if at > before),
            "{state:?}"
        );
    }
    let _unused = &clock;
    let kept_aside = fingerprint(&disk.join("aside"));
    assert!(!kept_aside.is_empty(), "the damaged bytes are kept aside");
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-007
#[test]
fn an_unknown_volume_is_never_written_without_a_decision() {
    let work = fresh_folder("unknown");
    let (root, _) = tree(&work, "tree", plain(22, 4));
    let (config, disk) = config_with_volume(&work);
    let clock = ManualHostClock::new(START_MS);
    let mut engine = Engine::open(&config, Box::new(clock.clone())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    fs::write(disk.join("photo.jpg"), b"someone's own file").unwrap();
    let before = fingerprint(&disk);
    assert_eq!(engine.attach_volume(&disk).unwrap(), Recognition::Unknown);
    clock.advance(DAY_MS);
    engine.run_until_idle().unwrap();
    assert_eq!(fingerprint(&disk), before, "an unknown volume was written");
    assert!(engine.place(place(VOLUME)).is_none());

    // Another archive's volume: recognised, never written, and never labelled over.
    let foreign = work.join("foreign");
    fs::create_dir_all(&foreign).unwrap();
    let label = VolumeLabel {
        volume: smriti_store::PlaceId(place(VOLUME).0),
        archive: ArchiveId([0x99; 16]),
        first_written_ms: START_MS,
        media_life_days: None,
    };
    drop(RemovablePlace::create(&foreign, label, FolderSetup::new(1)).unwrap());
    let foreign_before = fingerprint(&foreign);
    let found = engine.attach_volume(&foreign).unwrap();
    assert!(
        matches!(found, Recognition::OtherArchive { .. }),
        "{found:?}"
    );
    assert!(matches!(
        engine.label_volume(&foreign, place(VOLUME)),
        Err(EngineError::VolumeNotBlank)
    ));
    assert_eq!(fingerprint(&foreign), foreign_before);

    // The person's decision labels the blank volume; only then is it written.
    assert!(engine.label_volume(&disk, place(VOLUME)).unwrap().is_ours());
    drive_until_written(&mut engine, &clock);
    assert!(
        disk.join("photo.jpg").exists(),
        "a file of the person's was touched"
    );
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-008
#[test]
fn waiting_writes_run_only_after_the_read_only_check() {
    let (work, disk, clock, mut engine) = engine_with_written_volume("order");
    engine.detach_volume(place(VOLUME)).unwrap();
    let before: Vec<ObjectId> = engine.index().objects().collect();
    // New objects arrive while the volume is away: their third copies wait for it.
    let (more, _) = tree(&work, "more", plain(23, 5));
    engine
        .adopt_tree(&more, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let new: Vec<ObjectId> = engine
        .index()
        .objects()
        .filter(|object| !before.contains(object))
        .collect();
    assert_eq!(new.len(), 5);
    for object in &new {
        assert_eq!(state_at(&engine, *object, VOLUME), None);
    }
    let manifest_away = read_manifest(&disk).unwrap();
    let _ = events(&mut engine);

    let found = engine.attach_volume(&disk).unwrap();
    assert_eq!(
        found,
        Recognition::Ours {
            label: found.label().unwrap()
        }
    );
    let seen = events(&mut engine);
    let Some(VolumeEvent::Checked(check)) = seen.get(1) else {
        panic!("{seen:?}");
    };
    // The check saw the volume as it came back: only the old copies, none of the new.
    assert_eq!(check.intact, before.len() as u64);
    assert!(matches!(seen.get(2), Some(VolumeEvent::Attached(_))));
    for (key, _) in manifest_away.iter() {
        assert!(read_manifest(&disk).unwrap().get(key).is_some());
    }
    drive_until_written(&mut engine, &clock);
    for object in &new {
        assert!(verified_at(&engine, *object, VOLUME), "{object:?}");
    }
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-010
#[test]
fn an_old_volume_gives_one_renewal_warning() {
    let (work, _disk, clock, mut engine) = engine_with_written_volume("age");
    let _ = events(&mut engine);
    let age = engine.volume_age(place(VOLUME)).unwrap();
    assert_eq!(age.first_written_ms, START_MS);
    assert_eq!(age.limit_ms, RENEWAL_AGE_DEFAULT_MS);
    assert!(!age.renewal_due);
    assert!(engine.check_renewals().is_empty());

    clock.advance(RENEWAL_AGE_DEFAULT_MS - age.age_ms - 1);
    assert!(engine.check_renewals().is_empty());
    clock.advance(1);
    let due = engine.check_renewals();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].age_ms, RENEWAL_AGE_DEFAULT_MS);
    assert_eq!(events(&mut engine), [VolumeEvent::RenewalDue(due[0])]);
    // Once per run: still due, but no second warning.
    assert_eq!(engine.check_renewals().len(), 1);
    assert!(events(&mut engine).is_empty());
    fs::remove_dir_all(&work).unwrap();
}
