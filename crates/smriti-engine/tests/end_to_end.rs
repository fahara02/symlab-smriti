//! The engine end to end on real folder places: an invented tree is adopted and kept at three
//! places, read back and checked; copies are removed only with proof; damage and loss found by
//! checks are repaired; the index is rebuilt from the places' files byte for byte; a reopened
//! engine goes on from its journal.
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

use smriti_core::{
    Answer, CopyState, Decision, DomainLevel, Failure, ObjectId, ObjectRecord, TimeMs, valid_count,
};
use smriti_engine::{Engine, HostClock, ManualHostClock, SystemHostClock, rebuild_index};
use smriti_layout::generator::{InventedChecker, TreeSpec, invented_config};
use smriti_layout::native::{self, ObjectState};
use support::*;

const DAY_MS: u64 = 86_400_000;
/// A moment to start manual clocks at: some time in 2027, as the host's wall clock would be.
const START_MS: u64 = 1_800_000_000_000;

fn objects(engine: &Engine) -> Vec<ObjectId> {
    engine.index().objects().collect()
}

fn record(engine: &Engine, object: ObjectId) -> ObjectRecord {
    engine.record(object).unwrap().expect("in the index")
}

fn state_at(engine: &Engine, object: ObjectId, n: u8) -> Option<CopyState> {
    record(engine, object).copy_at(place(n))
}

fn verified(state: Option<CopyState>) -> bool {
    matches!(state, Some(CopyState::Verified { .. }))
}

fn assert_no_failures(engine: &Engine) {
    let report = engine.report();
    assert_eq!(report.failures, 0, "failures: {:?}", report.recent_failures);
}

// covers: REQ-ENGINE-001, REQ-ENGINE-002
#[test]
fn an_invented_tree_is_kept_at_three_places_and_read_back() {
    let work = fresh_folder("adopt");
    let spec = TreeSpec {
        seed: 7,
        files: 60,
        sources: 2,
        group_files_max: 8,
        anomalies: true,
    };
    let (root, summary) = tree(&work, "tree", spec);
    let before = fingerprint(&root);
    let config = three_places(&work);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    eprintln!("{adopted:?}\n{:?}", engine.report());
    // The anomalies: one file states a wrong whole-file hash, one a wrong sender hash.
    assert_eq!(adopted.held_back, 2);
    assert_eq!(adopted.offered, summary.files - 2);
    assert_eq!(engine.report().accepted, adopted.offered);
    assert_eq!(engine.index().len() as u64, adopted.offered);
    assert_no_failures(&engine);
    let now = TimeMs(SystemHostClock::new().now_ms());
    for object in objects(&engine) {
        let record = record(&engine, object);
        for n in 1..=3 {
            assert!(verified(record.copy_at(place(n))), "{object:?} at {n}");
            let folder = engine.place(place(n)).unwrap();
            assert_eq!(copy_hash(folder, object), Some(object), "bytes at {n}");
            let state = native::read_object(folder, &smriti_layout::ObjectId(object.0)).unwrap();
            let ObjectState::Committed(manifest) = state else {
                panic!("{object:?} at {n}: {state:?}");
            };
            assert_eq!(manifest.size, record.size.0);
            assert_eq!(manifest.names.len(), 1);
        }
        let places = engine.archive().places();
        assert_eq!(valid_count(&record, places, DomainLevel::Device, now), 3);
    }
    assert_eq!(fingerprint(&root), before, "the tree was written");
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-003
#[test]
fn a_copy_is_removed_only_with_approval_and_proof() {
    let work = fresh_folder("remove");
    let (root, _) = tree(&work, "tree", plain(11, 12));
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    let mut engine = Engine::open(&config, Box::new(clock.clone())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let all = objects(&engine);
    let (first, second) = (all[0], all[1]);

    // With every place attached the proof is at hand: the copy at place 1 goes.
    let answer = engine
        .decide(Decision::ApproveRemoval {
            object: first,
            place: place(1),
        })
        .unwrap();
    assert_eq!(answer, Answer::Taken);
    assert_eq!(state_at(&engine, first, 1), Some(CopyState::Removed));
    assert_eq!(copy_hash(engine.place(place(1)).unwrap(), first), None);
    for n in [2, 3] {
        assert!(verified(state_at(&engine, first, n)));
        assert_eq!(
            copy_hash(engine.place(place(n)).unwrap(), first),
            Some(first)
        );
    }

    // Two copies are left, on two devices: removing one more would leave too few witnesses.
    engine
        .decide(Decision::ApproveRemoval {
            object: first,
            place: place(2),
        })
        .unwrap();
    assert!(verified(state_at(&engine, first, 2)));
    assert_eq!(
        copy_hash(engine.place(place(2)).unwrap(), first),
        Some(first)
    );

    // With the other site away there is no witness at another site: the copy stays.
    engine.set_away(place(3)).unwrap();
    engine
        .decide(Decision::ApproveRemoval {
            object: second,
            place: place(1),
        })
        .unwrap();
    assert!(verified(state_at(&engine, second, 1)));
    assert_eq!(
        copy_hash(engine.place(place(1)).unwrap(), second),
        Some(second)
    );
    let waiting = engine.report().recent_failures.iter().any(
        |failure| matches!(failure, Failure::RemovalWaiting { object, .. } if *object == second),
    );
    assert!(waiting, "{:?}", engine.report().recent_failures);

    // The site comes back; the approval waits in the index, and the next scan finds it.
    engine.attach(place(3)).unwrap();
    clock.advance(2 * 3_600_000);
    engine.run_until_idle().unwrap();
    assert_eq!(state_at(&engine, second, 1), Some(CopyState::Removed));
    assert_eq!(copy_hash(engine.place(place(1)).unwrap(), second), None);
    assert_eq!(
        copy_hash(engine.place(place(3)).unwrap(), second),
        Some(second)
    );
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-004
#[test]
fn damaged_and_missing_copies_are_found_by_checks_and_repaired() {
    let work = fresh_folder("repair");
    let (root, _) = tree(&work, "tree", plain(13, 10));
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    let mut engine = Engine::open(&config, Box::new(clock.clone())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let all = objects(&engine);
    let (damaged, missing) = (all[2], all[3]);
    let damaged_path = content_path(&config.places[1].root, damaged);
    fs::write(&damaged_path, b"other bytes on a bad sector").unwrap();
    fs::remove_file(content_path(&config.places[2].root, missing)).unwrap();

    clock.advance(31 * DAY_MS);
    engine.run_until_idle().unwrap();
    eprintln!("{:?}", engine.report());

    for n in 1..=3 {
        for object in [damaged, missing] {
            assert!(verified(state_at(&engine, object, n)), "{object:?} at {n}");
            let folder = engine.place(place(n)).unwrap();
            assert_eq!(copy_hash(folder, object), Some(object), "{object:?} at {n}");
        }
    }
    let aside = config.places[1].root.join("aside");
    let kept: Vec<_> = fingerprint(&aside)
        .into_iter()
        .filter(|(_, size, _)| *size == 27)
        .collect();
    assert_eq!(kept.len(), 1, "the damaged bytes are kept aside");
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-005, REQ-ENGINE-006
#[test]
fn the_index_rebuilt_from_the_files_equals_the_index_before() {
    let work = fresh_folder("rebuild");
    let (root, _) = tree(&work, "tree", plain(17, 40));
    let config = three_places(&work);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let first = objects(&engine)[0];
    engine
        .decide(Decision::ApproveRemoval {
            object: first,
            place: place(3),
        })
        .unwrap();
    assert_eq!(state_at(&engine, first, 3), Some(CopyState::Removed));
    let live = engine.index().bytes();
    let index_path = engine.close().unwrap();
    let before = fs::read(&index_path).unwrap();
    assert_eq!(before, live, "the index file is the live index");

    fs::remove_file(&index_path).unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    rebuilt.write_file(&index_path).unwrap();
    assert_eq!(
        fs::read(&index_path).unwrap(),
        before,
        "rebuilt from the files"
    );
    eprintln!("index of {} objects: {} bytes", rebuilt.len(), before.len());

    // Reopened, the engine replays the journals into the same index, under a new run number,
    // and an object offered again is not written again.
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    assert_eq!(engine.epoch().0, 2);
    assert_eq!(engine.index().bytes(), before);
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert_eq!(engine.report().already_accepted, adopted.offered);
    assert_eq!(engine.report().receipts, 0);
    let (more, summary) = tree(&work, "more", plain(19, 10));
    engine
        .adopt_tree(&more, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert_eq!(engine.report().accepted, summary.files);
    assert_eq!(engine.index().len(), 50);
    assert_no_failures(&engine);
    let index_path = engine.close().unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), fs::read(&index_path).unwrap());
    fs::remove_dir_all(&work).unwrap();
}
