//! Guarantee 12, Keeps working: nothing waits for ever; every wish is given up at its deadline;
//! a failing place does not stop the others; a moment earlier than the last counts as the last.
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

// covers: REQ-WORK-001
#[test]
fn a_wish_never_answered_is_given_up_at_its_deadline() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    let step = bench.step(Command::Accept(incoming(1)));
    let fetch = step
        .wishes
        .iter()
        .find(|wish| matches!(wish.kind, WishKind::Fetch { .. }))
        .cloned()
        .unwrap();
    assert!(step.next_deadline.is_some_and(|at| at <= fetch.deadline));
    let early = bench.tick_at(fetch.deadline.0 - 1);
    assert!(
        !early
            .failures
            .contains(&Failure::TimedOut { wish: fetch.id }),
        "not given up early"
    );
    let due = bench.tick_at(fetch.deadline.0);
    assert!(due.failures.contains(&Failure::TimedOut { wish: fetch.id }));
    assert!(
        due.wishes
            .iter()
            .any(|wish| wish.kind == WishKind::Forget { wish: fetch.id })
    );
    assert!(bench.has_event(|event| matches!(event, EventKind::NotAccepted { .. })));
}

// covers: REQ-WORK-002
#[test]
fn a_place_that_fails_every_wish_does_not_stop_the_others() {
    let mut world = World::new(Config::calm(6, five_places(), 4));
    world.stores[1].medium.io_errors = 1_000;
    world.start();
    for n in 1..=4 {
        world.offer(n);
    }
    world.run_until(20 * DAY_MS);
    for n in 1..=4 {
        let record = &world.index.objects[&object(n)];
        let count = valid_count(
            record,
            &world.index.places,
            DomainLevel::Device,
            world.host_now(),
        );
        assert_eq!(count, 3, "{record:?}");
    }
}

// covers: REQ-WORK-003
#[test]
fn a_moment_earlier_than_the_last_counts_as_the_last() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.now = 10_000_000;
    bench.step(Command::Tick);
    bench.now = 5;
    let step = bench.step(Command::Accept(incoming(1)));
    let deadline = step.wishes[0].deadline;
    assert!(
        deadline.0 >= 10_000_000 + 30_000,
        "the deadline counts from the latest moment"
    );
}

// Deliberate break: in crates/smriti-core/src/archive/deadlines.rs, `expire` gives up nothing:
// ".filter(|(_, flight)| flight.deadline.has_come(now))" becomes ".filter(|_| false)".
// Result recorded in docs/deliberate-breaks.md.

// covers: REQ-WORK-004
#[test]
fn a_journal_record_every_place_refuses_waits_a_growing_pause_and_goes_on_once_one_takes_it() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    let is_append = |kind: &WishKind| matches!(kind, WishKind::AppendJournal { .. });
    // Every other wish answered well; every journal append refused as a full place would.
    let fails = |bench: &mut Bench| {
        let mut failed = 0;
        for _ in 0..400 {
            let Some(wish) = bench.pending.first().cloned() else {
                break;
            };
            if is_append(&wish.kind) {
                bench.pending.remove(0);
                bench.answer(&wish, WishAnswer::Failed(WishFailure::Full));
                failed += 1;
            } else if let Some(answer) = bench.good_answer(&wish) {
                bench.answer(&wish, answer);
            } else {
                bench.pending.remove(0);
            }
        }
        failed
    };
    // An offered object: its facts are journaled.
    bench.step(Command::Accept(incoming(1)));
    let first = fails(&mut bench);
    assert!(first > 0, "the record was sent to the places");
    // Every place refused: nothing is sent again at once, however often the archive steps.
    for _ in 0..50 {
        bench.tick_at(bench.now);
        assert!(
            !bench.pending.iter().any(|wish| is_append(&wish.kind)),
            "sent again at once"
        );
    }
    // The pause doubles with each failed round of appends (four places refused in each: a round
    // counts once), from 1 s, bounded by a minute: 1, 2, 4, 8, 16, 32, 60, 60 s. The host steps
    // at each deadline the archive names (the 50 steps above moved the clock a few ms past
    // the first pause's start).
    let mut last_round_at = bench.now;
    for round in 0..8_u32 {
        let mut sent_again = 0;
        for _ in 0..200 {
            let due = bench
                .tick_at(bench.now)
                .next_deadline
                .expect("a deadline")
                .0;
            bench.tick_at(due.max(bench.now + 1));
            sent_again = fails(&mut bench);
            if sent_again > 0 {
                break;
            }
        }
        assert!(
            sent_again > 0,
            "round {round}: sent again once its pause ended"
        );
        let gap = bench.now - last_round_at;
        let pause = (1_000_u64 << round).min(60_000);
        assert!(
            (pause - 50..pause + 500).contains(&gap),
            "round {round}: a pause of {pause} ms wanted, {gap} ms between the rounds"
        );
        last_round_at = bench.now;
    }
    // A place attached again ends the pause at once.
    bench.attach(place(1));
    bench.tick_at(bench.now);
    assert!(
        bench.pending.iter().any(|wish| is_append(&wish.kind)),
        "sent again at once when a place is attached"
    );
    // Once a place takes it, the record commits and the work goes on.
    for _ in 0..200 {
        let due = bench
            .tick_at(bench.now)
            .next_deadline
            .expect("a deadline")
            .0;
        bench.tick_at(due.max(bench.now + 1));
        if bench.pending.iter().any(|wish| is_append(&wish.kind)) {
            break;
        }
    }
    while let Some(wish) = bench.take(is_append) {
        bench.answer(&wish, WishAnswer::Done);
    }
    assert!(bench.has_event(|event| matches!(event, EventKind::Committed { .. })));
}
