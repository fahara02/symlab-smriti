//! Guarantee 7, History survives a restore: corrections, links, withdrawals and removals live in
//! the journal, which every place carries; journals merge by (number, writer); readings that
//! differ and gaps stop for a person; the newest journal wins over an old disk's. This file
//! restores old disks after corrections, edits, cuts and removes records, and resumes.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    missing_docs,
    unused_results
)]
#![allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::print_stdout
)]
#![allow(clippy::wildcard_enum_match_arm, clippy::let_underscore_must_use)]
#![allow(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

#[path = "../support/mod.rs"]
mod support;

use smriti_core::*;
use support::setup::*;
use support::world::{Config, World};

fn calm_world(seed: u64) -> World {
    let mut world = World::new(Config::calm(seed, four_places(), 3));
    world.start();
    for n in 1..=3 {
        world.offer(n);
    }
    world.run_until(5 * DAY_MS);
    world
}

fn reopen(world: &mut World) {
    world.crash();
    world.run_until(world.now + DAY_MS);
}

// covers: REQ-HISTORY-001
#[test]
fn an_old_disk_restored_after_corrections_keeps_the_corrections() {
    let mut world = calm_world(1);
    let old: Vec<_> = world
        .stores
        .iter()
        .map(|store| (store.files.clone(), store.journal.clone()))
        .collect();
    world.step(Command::Decide(Decision::Link {
        object: object(2),
        derived_from: Some(object(1)),
    }));
    world.step(Command::Decide(Decision::Withdraw { object: object(3) }));
    world.run_until(world.now + DAY_MS);
    let (files, journal) = old[0].clone();
    world.stores[0].files = files;
    world.stores[0].journal = journal;
    world.stores[0].restart();
    reopen(&mut world);
    assert!(world.archive.as_ref().unwrap().is_running());
    assert_eq!(
        world.index.objects[&object(2)].derived_from,
        Some(object(1))
    );
    assert!(world.index.objects[&object(3)].withdrawn);
    world.check_rebuild();
}

/// A sound record with other facts under the same (number, writer) as `bytes`.
fn forged(bytes: &[u8]) -> Vec<u8> {
    let mut sealed = SealedRecord::from_bytes(bytes, &StandHash).unwrap();
    sealed
        .record
        .facts
        .push(Fact::Withdrawn { object: object(1) });
    SealedRecord::seal(sealed.record, &StandHash).to_bytes()
}

// covers: REQ-HISTORY-002
#[test]
fn a_line_edited_at_one_place_stops_for_a_person_who_resumes_under_a_new_writer() {
    let mut world = calm_world(2);
    world.stops_allowed = true;
    let key = *world.stores[0].journal.keys().next().unwrap();
    let bytes = world.stores[0].journal[&key].bytes.clone();
    world.stores[0].journal.get_mut(&key).unwrap().bytes = forged(&bytes);
    reopen(&mut world);
    let archive = world.archive.as_ref().unwrap();
    assert_eq!(
        archive.stop(),
        Some(Stop::Conflict {
            number: RecordNo(key.0),
            writer: key.1
        })
    );
    let step = world.step(Command::Accept(incoming(9)));
    assert_eq!(step.answer, Answer::Refused(Refused::Stopped));
    let step = world.step(Command::Decide(Decision::Resume { writer: writer(9) }));
    assert_eq!(step.answer, Answer::Taken);
    assert!(world.archive.as_ref().unwrap().is_running());
}

// covers: REQ-HISTORY-002
#[test]
fn a_torn_last_record_is_left_out_without_a_stop() {
    let mut world = calm_world(3);
    world.stops_allowed = true;
    let last = *world.stores[0].journal.keys().last().unwrap();
    for store in &mut world.stores {
        if let Some(record) = store.journal.get_mut(&last) {
            let half = record.bytes.len() / 2;
            record.bytes.truncate(half);
        }
    }
    world.committed.remove(&last);
    reopen(&mut world);
    assert!(
        world.archive.as_ref().unwrap().is_running(),
        "a torn tail is no stop"
    );
}

// covers: REQ-HISTORY-003
#[test]
fn a_record_missing_everywhere_in_the_middle_holds_what_follows_and_stops() {
    let mut world = calm_world(4);
    world.stops_allowed = true;
    let keys: Vec<_> = world.stores[0].journal.keys().copied().collect();
    assert!(keys.len() >= 3);
    let middle = keys[keys.len() / 2];
    for store in &mut world.stores {
        store.journal.remove(&middle);
    }
    reopen(&mut world);
    let stop = world.archive.as_ref().unwrap().stop();
    assert!(matches!(stop, Some(Stop::Gap { .. })), "{stop:?}");
    let largest = keys.iter().map(|key| key.0).max().unwrap();
    world.step(Command::Decide(Decision::Resume { writer: writer(9) }));
    world.attach_all();
    world.offer(9);
    world.run_until(world.now + DAY_MS);
    let numbers: Vec<u64> = world.stores[0]
        .journal
        .keys()
        .filter(|key| key.1 == writer(9))
        .map(|key| key.0)
        .collect();
    assert!(!numbers.is_empty());
    assert!(
        numbers.iter().all(|number| *number > largest),
        "new records number past the held ones"
    );
}

// Deliberate break: in crates/smriti-core/src/journal/merge.rs, let the first reading win when
// readings differ (as an old disk's would): "return RoundOutcome::Stop(Stop::Conflict { number,
// writer });" in `take`'s hash comparison becomes a no-op ("{}").
// Result recorded in docs/deliberate-breaks.md.
