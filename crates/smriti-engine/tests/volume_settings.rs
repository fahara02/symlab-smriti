//! Removable volumes made configurable and dynamic: named settings changed at run time by
//! recorded changes that replay to the same state, volumes registered and retired live, a
//! host's recogniser, and custody (location, custodian, check-out and check-in).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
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
    CheckIn, CheckOnAttach, CheckOut, Engine, EngineConfig, EngineError, ManualHostClock,
    PlaceSpec, RENEWAL_AGE_DEFAULT_MS, Reason, SettingProblem, VolumeChange, VolumeEvent,
    VolumeRegistration, VolumeSpec,
};
use smriti_layout::generator::{InventedChecker, invented_config};
use smriti_store::{
    ArchiveId, DefaultRecogniser, Depth, Recogniser, Recognition, VolumeError, VolumeFolder,
};
use support::*;

const DAY_MS: u64 = 86_400_000;
const START_MS: u64 = 1_800_000_000_000;
const ARCHIVE: ArchiveId = ArchiveId([0x5a; 16]);
const VOLUME: u8 = 4;

fn config(work: &Path) -> (EngineConfig, PathBuf) {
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

fn keeper(why: &str) -> Reason {
    Reason::new("person 7", why)
}

fn open(config: &EngineConfig, clock: &ManualHostClock) -> Engine {
    Engine::open(config, Box::new(clock.clone())).unwrap()
}

fn with_tree(label: &str) -> (PathBuf, EngineConfig, PathBuf, ManualHostClock, Engine) {
    let work = fresh_folder(label);
    let (root, _) = tree(&work, "tree", plain(31, 4));
    let (config, disk) = config(&work);
    let clock = ManualHostClock::new(START_MS);
    let mut engine = open(&config, &clock);
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    (work, config, disk, clock, engine)
}

// covers: REQ-VOLUME-012
#[test]
fn a_renewal_age_changed_mid_run_takes_effect_and_replays() {
    let (work, config, disk, clock, mut engine) = with_tree("renewal");
    assert!(engine.label_volume(&disk, place(VOLUME)).unwrap().is_ours());
    assert_eq!(
        engine.volume_settings().renewal_age_ms,
        RENEWAL_AGE_DEFAULT_MS
    );
    clock.advance(400 * DAY_MS);
    assert!(engine.check_renewals().is_empty(), "four years by default");

    let one_year = 365 * DAY_MS;
    let entry = engine
        .change_volumes(
            VolumeChange::RenewalAge(one_year),
            &keeper("these disks fail early"),
        )
        .unwrap();
    assert_eq!(
        (entry.who.as_str(), entry.at_ms),
        ("person 7", START_MS + 400 * DAY_MS)
    );
    let due = engine.check_renewals();
    assert_eq!(due.len(), 1, "due at once under the new age");
    assert_eq!(due[0].limit_ms, one_year);
    let refused = engine.change_volumes(VolumeChange::RenewalAge(5), &keeper("typo"));
    assert!(matches!(
        refused,
        Err(EngineError::VolumeSetting(SettingProblem::RenewalAge))
    ));
    let settings = engine.volume_settings().clone();
    let log = engine.volume_log().to_vec();
    assert_eq!(log.len(), 1, "a refused change is not recorded");
    engine.close().unwrap();

    // The files are enough: a reopened engine replays the record to the same state.
    let mut again = open(&config, &clock);
    assert_eq!(again.volume_settings(), &settings);
    assert_eq!(again.volume_log(), log.as_slice());
    assert!(again.attach_volume(&disk).unwrap().is_ours());
    assert_eq!(again.check_renewals().len(), 1);
    again.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-011
#[test]
fn folder_depth_and_check_on_attach_are_settings() {
    let (work, config, disk, _clock, mut engine) = with_tree("settings");
    let folder = VolumeFolder::new(".volume").unwrap();
    for change in [
        VolumeChange::Folder(folder.clone()),
        VolumeChange::Depth(Depth::Sizes),
        VolumeChange::CheckOnAttach(CheckOnAttach::Nothing),
        VolumeChange::MediaLife(Some(1_000)),
    ] {
        engine
            .change_volumes(change, &keeper("site policy"))
            .unwrap();
    }
    let found = engine.label_volume(&disk, place(VOLUME)).unwrap();
    assert_eq!(found.label().unwrap().media_life_days, Some(1_000));
    assert!(disk.join(".volume").join("volume-label").exists());
    let (seen, _) = engine.take_volume_events();
    assert!(
        !seen
            .iter()
            .any(|event| matches!(event, VolumeEvent::Checked(_))),
        "nothing checked on attach: {seen:?}"
    );
    let settings = engine.volume_settings().clone();
    engine.close().unwrap();
    let again = open(&config, &ManualHostClock::new(START_MS));
    assert_eq!(again.volume_settings(), &settings);
    again.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-013
#[test]
fn volumes_are_registered_and_retired_live_and_replay() {
    let (work, config, _disk, clock, mut engine) = with_tree("register");
    let second = work.join("second-disk");
    fs::create_dir_all(&second).unwrap();
    let registration = VolumeRegistration {
        id: place(5),
        root: second.clone(),
        nodes: nodes(4, 5),
        archive: ARCHIVE,
    };
    engine
        .register_volume(registration.clone(), &keeper("a new disk"))
        .unwrap();
    assert!(matches!(
        engine.register_volume(registration, &keeper("again")),
        Err(EngineError::VolumeAttached(_))
    ));
    assert!(engine.label_volume(&second, place(5)).unwrap().is_ours());
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    for _round in 0..12 {
        clock.advance(2 * 3_600_000);
        engine.run_until_idle().unwrap();
    }
    for object in &objects {
        let state = engine.record(*object).unwrap().unwrap().copy_at(place(5));
        assert!(
            matches!(state, Some(CopyState::Verified { .. })),
            "{state:?}"
        );
    }
    engine
        .retire_volume(place(VOLUME), &keeper("cracked case"))
        .unwrap();
    assert!(matches!(
        engine.attach_volume(&work.join("disk")),
        Ok(Recognition::Unknown) | Err(EngineError::VolumeNotConfigured(_))
    ));
    engine.close().unwrap();

    let mut again = open(&config, &clock);
    assert!(
        again.place(place(5)).is_none(),
        "registered, away until mounted"
    );
    assert!(again.attach_volume(&second).unwrap().is_ours());
    assert!(matches!(
        again.detach_volume(place(VOLUME)),
        Err(EngineError::NotAVolume(_))
    ));
    again.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

/// A host's recogniser that also wants a serial-number file on the volume.
struct NeedsSerial;

impl Recogniser for NeedsSerial {
    fn recognise(
        &self,
        root: &Path,
        name: &VolumeFolder,
        for_archive: (ArchiveId, Depth),
    ) -> Result<Recognition, VolumeError> {
        if !root.join("SERIAL").exists() {
            return Ok(Recognition::Unknown);
        }
        DefaultRecogniser.recognise(root, name, for_archive)
    }
}

// covers: REQ-VOLUME-014
#[test]
fn a_hosts_recogniser_adds_its_own_label_checks() {
    let (work, _config, disk, _clock, mut engine) = with_tree("recogniser");
    assert!(engine.label_volume(&disk, place(VOLUME)).unwrap().is_ours());
    engine.detach_volume(place(VOLUME)).unwrap();
    engine.set_recogniser(Box::new(NeedsSerial));
    assert_eq!(engine.attach_volume(&disk).unwrap(), Recognition::Unknown);
    assert!(engine.place(place(VOLUME)).is_none());
    fs::write(disk.join("SERIAL"), b"WD-1234").unwrap();
    assert!(engine.attach_volume(&disk).unwrap().is_ours());
    engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-VOLUME-015, REQ-VOLUME-016
#[test]
fn custody_is_recorded_by_people_never_guessed_and_replays() {
    let (work, config, disk, clock, mut engine) = with_tree("custody");
    let volume = place(VOLUME);
    assert!(engine.label_volume(&disk, volume).unwrap().is_ours());
    engine
        .set_volume_location(volume, "shelf 2, room B", &keeper("first shelved"))
        .unwrap();
    engine
        .set_volume_custodian(volume, "person 7", &keeper("keeps the shelf"))
        .unwrap();
    engine.detach_volume(volume).unwrap();
    let out = CheckOut {
        taken_by: "person 9".to_owned(),
        to: "the other site".to_owned(),
    };
    engine
        .check_out_volume(volume, out, &keeper("off-site copy"))
        .unwrap();
    let custody = engine.volume_custody(volume);
    assert_eq!(custody.location.as_deref(), Some("the other site"));
    assert_eq!(custody.checked_out.as_ref().unwrap().why, "off-site copy");

    // Mounted somewhere else: recognised, and the location stays what a person recorded.
    let elsewhere = work.join("mounted-elsewhere");
    fs::rename(&disk, &elsewhere).unwrap();
    assert!(engine.attach_volume(&elsewhere).unwrap().is_ours());
    assert_eq!(engine.volume_custody(volume), custody);

    clock.advance(31 * DAY_MS);
    let overdue = engine.overdue_volumes();
    assert_eq!(overdue, [(volume, 31 * DAY_MS)]);
    engine.overdue_volumes();
    let (seen, _) = engine.take_volume_events();
    let alerts = seen
        .iter()
        .filter(|event| matches!(event, VolumeEvent::CheckedOutTooLong { .. }))
        .count();
    assert_eq!(alerts, 1, "one alert per check-out");

    let back = CheckIn {
        returned_by: "person 9".to_owned(),
        location: "shelf 3, room B".to_owned(),
        condition: "fine".to_owned(),
    };
    engine
        .check_in_volume(volume, back, &keeper("back"))
        .unwrap();
    let custody = engine.volume_custody(volume);
    assert_eq!(custody.location.as_deref(), Some("shelf 3, room B"));
    assert_eq!(custody.custodian.as_deref(), Some("person 7"));
    assert!(custody.checked_out.is_none());
    assert!(engine.overdue_volumes().is_empty());
    let history = engine.custody_history(volume);
    assert_eq!(history.len(), 4);
    engine.close().unwrap();

    let again = open(&config, &clock);
    assert_eq!(again.custody_history(volume), history);
    assert_eq!(again.volume_custody(volume), custody);
    again.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}
