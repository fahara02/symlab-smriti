//! Guarantee 9, Every stop is survivable: every wish is idempotent and given out before it is
//! done; a crash at any step opens again from the files; temporary files of earlier runs are
//! cleaned; an answer to a wish of an earlier run is refused. This file crashes the engine after
//! every step of a run with removals.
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

// covers: REQ-STOP-001
#[test]
fn a_crash_after_every_step_keeps_every_guarantee() {
    let mut runs = 0;
    for crash_at in 1..160 {
        let mut world = World::new(Config::calm(crash_at, five_places(), 3));
        world.start();
        world.run_until(60_000);
        world.crash_at = Some(world.steps + crash_at);
        for n in 1..=3 {
            world.offer(n);
        }
        world.run_until(2 * DAY_MS);
        if world.archive.is_some() {
            world.step(Command::Decide(Decision::ApproveRemoval {
                object: object(1),
                place: place(1),
            }));
        }
        world.run_until(40 * DAY_MS);
        world.settling = true;
        world.run_until(140 * DAY_MS);
        world.final_checks();
        runs += 1;
    }
    assert_eq!(runs, 159);
}

// covers: REQ-STOP-002
#[test]
fn temporary_files_of_earlier_runs_are_cleaned_and_their_answers_refused() {
    let mut world = World::new(Config::calm(2, four_places(), 1));
    world.start();
    world.offer(1);
    world.run_until(DAY_MS);
    let stale = WishId {
        epoch: Epoch(1),
        number: 3,
    };
    for store in &mut world.stores {
        store.temps.insert(
            stale,
            support::store::Temp {
                content: object(1),
                durable: true,
                reported: true,
            },
        );
    }
    world.crash();
    world.run_until(world.now + DAY_MS);
    for store in &world.stores {
        assert!(
            store.temps.keys().all(|id| id.epoch.0 >= world.epoch),
            "old temporary files cleaned"
        );
    }
    let step = world.step(Command::Answer {
        wish: stale,
        answer: WishAnswer::Done,
    });
    assert_eq!(step.answer, Answer::Refused(Refused::UnknownWish));
}

// Deliberate break: in crates/smriti-core/src/archive/writing.rs, write the receipt before the
// journal: in `stored`, after the `Stored` fact, add
// "st.emit(EventKind::Receipt { object, place: job.place, first: true });".
// Result recorded in docs/deliberate-breaks.md.
