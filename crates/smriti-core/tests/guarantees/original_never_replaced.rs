//! Guarantee 3, The original is never replaced: no wish writes over a file; an existing name
//! with other bytes is a mismatch; a damaged copy is moved aside and kept; a derived object is a
//! new object linked to its origin. This file plants foreign bytes under an object's name,
//! offers smaller versions and corrects links, and checks that the original's bytes never change.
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
use support::store::File;
use support::world::{Config, World};

fn planted(content: ObjectId) -> File {
    File {
        content,
        data_durable: true,
        name_durable: true,
        data_reported: true,
        name_reported: true,
        unreadable: false,
    }
}

// covers: REQ-ORIGINAL-001, REQ-ORIGINAL-002
#[test]
fn foreign_bytes_under_the_name_are_kept_aside_and_never_written_over() {
    let mut world = World::new(Config::calm(3, five_places(), 1));
    world.start();
    for store in &mut world.stores {
        store.files.insert(object(1), planted(garbage(77)));
    }
    world.stores[4].files.remove(&object(1));
    world.offer(1);
    world.run_until(90 * DAY_MS);
    world.settling = true;
    world.run_until(200 * DAY_MS);
    let mut set_aside = 0;
    for store in &world.stores[..4] {
        let kept_aside = store.aside.contains(&(object(1), garbage(77)));
        let untouched = store
            .files
            .get(&object(1))
            .is_some_and(|file| file.content == garbage(77));
        assert!(
            kept_aside || untouched,
            "the foreign bytes at {:?} were destroyed",
            store.id()
        );
        set_aside += usize::from(kept_aside);
    }
    assert!(
        set_aside >= 2,
        "repair moved foreign bytes aside before writing"
    );
    world.final_checks();
    let record = &world.index.objects[&object(1)];
    let counted = valid_count(
        record,
        &world.index.places,
        DomainLevel::Device,
        world.host_now(),
    );
    assert!(counted >= 3, "{record:?}");
}

// covers: REQ-ORIGINAL-003
#[test]
fn a_derived_version_is_a_new_object_and_a_correction_moves_no_byte() {
    let mut world = World::new(Config::calm(4, four_places(), 2));
    world.start();
    world.offer(1);
    world.run_until(DAY_MS);
    let mut smaller = incoming(2);
    smaller.size = ByteCount(10);
    smaller.derived_from = Some(object(1));
    world.step(Command::Accept(smaller));
    world.run_until(2 * DAY_MS);
    let before: Vec<_> = world
        .stores
        .iter()
        .map(|store| store.files.get(&object(1)).cloned())
        .collect();
    world.step(Command::Decide(Decision::Link {
        object: object(2),
        derived_from: None,
    }));
    world.run_until(3 * DAY_MS);
    let after: Vec<_> = world
        .stores
        .iter()
        .map(|store| store.files.get(&object(1)).cloned())
        .collect();
    assert_eq!(before, after, "the original's files never change");
    assert!(
        world
            .stores
            .iter()
            .filter(|store| store.intact(object(1)))
            .count()
            >= 3
    );
    assert_eq!(world.index.objects[&object(2)].derived_from, None);
    assert!(world.index.objects.contains_key(&object(1)));
}

// covers: REQ-ORIGINAL-001
#[test]
fn a_mismatch_is_recorded_as_damage_never_as_a_copy() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    bench.settle(300);
    let mismatched = place(4);
    bench.tick_at(bench.now + 40 * DAY_MS);
    for _ in 0..300 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        let answer = match &wish.kind {
            WishKind::Publish { place, .. } if *place == mismatched => WishAnswer::Mismatch,
            WishKind::Check { place, .. } if *place == mismatched => WishAnswer::Hashed(garbage(1)),
            _ => match bench.good_answer(&wish) {
                Some(answer) => answer,
                None => {
                    bench.pending.remove(0);
                    continue;
                }
            },
        };
        bench.answer(&wish, answer);
    }
    let state = bench.index.objects[&object(1)].copy_at(mismatched);
    assert!(
        !matches!(state, Some(CopyState::Verified { .. })),
        "foreign bytes never count as the copy: {state:?}"
    );
}

// Deliberate break: in crates/smriti-core/src/archive/writing.rs, take a mismatch as stored:
//   "(WriteStage::Publish, WishAnswer::Mismatch) => Next::Mismatch," becomes
//   "(WriteStage::Publish, WishAnswer::Mismatch) => Next::Stored,".
// Result recorded in docs/deliberate-breaks.md.
