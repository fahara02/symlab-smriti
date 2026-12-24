//! Guarantee 2, Accepted means durable: the receipt follows only temporary file written,
//! flushed, published without replacing, folder flushed, read back and hashed, and the journal
//! record committed. A failed flush makes the content unknown: written again from the source.
//! This file walks the recipe wish by wish, fails flushes, and crashes the engine after every
//! step of a run.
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

fn kind_name(kind: &WishKind) -> &'static str {
    match kind {
        WishKind::WriteTemp { .. } => "temp",
        WishKind::SyncFile { .. } => "flush",
        WishKind::Publish { .. } => "publish",
        WishKind::SyncFolder { .. } => "folder",
        WishKind::ReadBack { .. } => "read back",
        WishKind::AppendJournal { .. } => "journal",
        _ => "other",
    }
}

// covers: REQ-DURABLE-001, REQ-ORDER-001
#[test]
fn the_receipt_comes_only_after_every_step_of_the_recipe_and_the_commit() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    let mut answered: Vec<&'static str> = Vec::new();
    let mut committed = false;
    for _ in 0..200 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        let Some(answer) = bench.good_answer(&wish) else {
            bench.pending.remove(0);
            continue;
        };
        answered.push(kind_name(&wish.kind));
        let step = bench.answer(&wish, answer);
        for event in &step.events {
            match &event.kind {
                EventKind::Committed { facts, .. } => {
                    committed |= facts.iter().any(|fact| matches!(fact, Fact::Stored { .. }));
                }
                EventKind::Receipt { first: true, .. } => {
                    assert!(committed, "receipt before its record was committed");
                    for step in ["temp", "flush", "publish", "folder", "read back", "journal"] {
                        assert!(
                            answered.contains(&step),
                            "receipt before {step}: {answered:?}"
                        );
                    }
                    let journals = answered.iter().filter(|name| **name == "journal").count();
                    assert!(journals >= 2, "two places hold the record first");
                    return;
                }
                _ => {}
            }
        }
    }
    panic!("no receipt: {answered:?}");
}

// covers: REQ-DURABLE-002
#[test]
fn a_failed_flush_starts_again_from_the_source_with_a_new_temporary_file() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    let mut first_temp = None;
    for _ in 0..100 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        if let WishKind::SyncFile { temp, .. } = wish.kind {
            if first_temp.is_none() {
                first_temp = Some(temp);
                let step = bench.answer(&wish, WishAnswer::Failed(WishFailure::FlushFailed));
                let rewrite = step.wishes.iter().find_map(|next| match next.kind {
                    WishKind::WriteTemp { source, .. } => Some((next.id, source)),
                    _ => None,
                });
                let (id, source) = rewrite.expect("written again");
                assert_ne!(Some(id), first_temp);
                assert_eq!(source, Source::Incoming, "from the source");
                continue;
            }
            assert_ne!(
                Some(temp),
                first_temp,
                "the failed file is never flushed again"
            );
        }
        if let WishKind::Publish { temp, .. } = wish.kind {
            assert_ne!(Some(temp), first_temp, "the failed file is never published");
        }
        let answer = bench.good_answer(&wish);
        match answer {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
    }
    assert!(bench.has_event(|event| matches!(event, EventKind::Receipt { first: true, .. })));
}

// covers: REQ-DURABLE-003
#[test]
fn an_object_no_place_can_take_is_not_accepted() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    for spot in four_places() {
        bench.step(Command::Place(PlaceChange::Away { place: spot.place }));
    }
    bench.step(Command::Accept(incoming(1)));
    bench.settle(50);
    assert!(bench.has_event(|event| matches!(event, EventKind::NotAccepted { .. })));
    assert!(!bench.has_event(|event| matches!(event, EventKind::Receipt { .. })));
}

// covers: REQ-DURABLE-001, REQ-STOP-001
#[test]
fn a_crash_after_any_step_of_a_run_leaves_no_receipt_without_durable_bytes() {
    let mut steps = 0;
    for crash_at in (1..400).step_by(3) {
        let mut world = World::new(Config::calm(crash_at, four_places(), 3));
        world.start();
        world.run_until(60_000);
        world.crash_at = Some(world.steps + crash_at);
        for n in 1..=3 {
            world.offer(n);
        }
        world.run_until(40 * DAY_MS);
        world.settling = true;
        world.run_until(150 * DAY_MS);
        world.final_checks();
        steps += world.steps;
    }
    println!("crash runs: {steps} steps");
}

// Deliberate break: in crates/smriti-core/src/archive/writing.rs, give the receipt when the
// file is published: in `on_answer`, for `Next::Wish(WriteStage::SyncFolder, ..)` also
// `st.emit(EventKind::Receipt { object, place: job.place, first: true })`.
// Result recorded in docs/deliberate-breaks.md.
