//! Guarantee 8, No starvation: one scheduler with classes and a stated bound; new work goes first
//! only within its share. This file keeps the queue of new work full for hundreds of turns while
//! checks fall due, and checks that the oldest wait of every class stays within its bound.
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

// covers: REQ-STARVE-001, REQ-STARVE-002
#[test]
fn a_stream_of_new_work_never_starves_the_checks() {
    let mut draft = small_settings(1);
    draft.window_entries_max = 2;
    let mut bench = Bench::new(&draft, &four_places());
    for n in 1..=6 {
        bench.step(Command::Accept(incoming(n)));
    }
    bench.settle(2_000);
    bench.tick_at(bench.now + 40 * DAY_MS);
    let mut next = 100;
    for _ in 0..3_000 {
        // A step limit: offers that no longer fill the queue end the test with a failure, never
        // a loop that runs for ever.
        let mut offers = 0;
        while bench.archive.queue_len(WorkClass::New) < 16 {
            assert!(offers < 64, "64 offers did not fill the queue of new work");
            bench.step(Command::Accept(incoming(next)));
            next += 1;
            offers += 1;
        }
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
        let waits = bench.archive.waits();
        for (index, class) in WorkClass::ALL.iter().enumerate() {
            let bound = bench.archive.wait_bound_turns(*class);
            assert!(
                waits.turns_max[index] <= bound,
                "{class:?} waited {} > {bound}",
                waits.turns_max[index]
            );
        }
    }
    let waits = bench.archive.waits();
    let check = 3;
    assert!(
        waits.served[check] >= 6,
        "checks served under the stream: {waits:?}"
    );
    assert!(waits.served[0] > 100, "new work went on: {waits:?}");
    println!(
        "longest waits in turns {:?} (bounds {:?}), in time {:?}",
        waits.turns_max,
        WorkClass::ALL.map(|class| bench.archive.wait_bound_turns(class)),
        waits.time_max
    );
}

// Deliberate break: in crates/smriti-core/src/plan/scheduler.rs, strict priority: in `next`,
// "let index = self.position.saturating_add(offset).checked_rem(length)?;" becomes
// "let index = offset;" so the cycle always starts with new work.
// Result recorded in docs/deliberate-breaks.md.

// covers: REQ-STARVE-003
#[test]
fn a_big_check_of_a_place_stays_within_the_bound_and_reads_every_copy() {
    let mut draft = small_settings(1);
    draft.window_entries_max = 2;
    draft.queue_slots_max = 4;
    let mut bench = Bench::new(&draft, &four_places());
    for n in 1..=48 {
        bench.step(Command::Accept(incoming(n)));
        bench.settle(400);
    }
    bench.settle(20_000);
    let asked = bench.now + 1;
    assert_eq!(
        bench.step(Command::CheckPlace(place(4))).answer,
        Answer::Taken
    );
    let mut next = 1_000;
    for _ in 0..6_000 {
        while bench.archive.queue_len(WorkClass::New) < 4 {
            bench.step(Command::Accept(incoming(next)));
            next += 1;
        }
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
        let waits = bench.archive.waits();
        for (index, class) in WorkClass::ALL.iter().enumerate() {
            let bound = bench.archive.wait_bound_turns(*class);
            assert!(
                waits.turns_max[index] <= bound,
                "{class:?} waited {} > {bound}",
                waits.turns_max[index]
            );
        }
    }
    bench.settle(50_000);
    let unchecked: Vec<ObjectId> = (1..=48)
        .map(object)
        .filter(|object| {
            let copy = bench.index.objects[object].copy_at(place(4));
            !matches!(copy, Some(CopyState::Verified { at }) if at.0 >= asked)
        })
        .collect();
    assert!(unchecked.is_empty(), "not read again: {unchecked:?}");
    let waits = bench.archive.waits();
    assert!(
        waits.served[1] >= 48,
        "served as a person's requests: {waits:?}"
    );
    assert!(waits.served[0] > 100, "new work went on: {waits:?}");
}
