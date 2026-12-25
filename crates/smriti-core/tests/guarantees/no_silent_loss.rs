//! Guarantee 1, No silent loss: every accepted object keeps its entry until a recorded decision
//! removes a copy; tombstones are permanent; a copy's state changes only by a fact; away is
//! never missing; a missing copy is revived only by a newer check. This file damages, removes
//! and hides files at random for a simulated year and checks the tally after every step.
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

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;
use support::setup::*;
use support::world::{Config, World};

/// Copy records of the index, by object, as a set of places.
fn copy_places(world: &World) -> BTreeMap<ObjectId, BTreeSet<PlaceId>> {
    world
        .index
        .objects
        .iter()
        .map(|(id, record)| (*id, record.copies.iter().map(|copy| copy.place).collect()))
        .collect()
}

// covers: REQ-LOSS-001
#[test]
fn files_damaged_removed_and_hidden_at_random_never_drop_an_entry_or_a_copy_record() {
    for seed in 0..6 {
        let mut world = World::new(Config::calm(seed, five_places(), 6));
        world.start();
        for n in 1..=6 {
            world.offer(n);
        }
        world.run_until(world.now + DAY_MS);
        let mut seen = copy_places(&world);
        for round in 0..120 {
            let store = world.rng.below(world.stores.len() as u64) as usize;
            let objects: Vec<ObjectId> = world.stores[store].files.keys().copied().collect();
            if let Some(object) = objects.first().copied() {
                let others = world
                    .stores
                    .iter()
                    .enumerate()
                    .any(|(index, other)| index != store && other.intact(object));
                if others {
                    match round % 3 {
                        0 => {
                            world.stores[store].files.remove(&object);
                        }
                        1 => {
                            world.stores[store].files.get_mut(&object).unwrap().content =
                                garbage(round)
                        }
                        _ => world.stores[store].attached = !world.stores[store].attached,
                    }
                }
            }
            world.run_until(world.now + 3 * DAY_MS);
            let now = copy_places(&world);
            for (object, places) in &seen {
                let kept = now.get(object).expect("entry kept");
                assert!(
                    places.is_subset(kept),
                    "seed {seed}: a copy record of {object:?} vanished"
                );
            }
            seen = now;
            let accepted = world.accepted.len();
            assert_eq!(accepted, 6, "seed {seed}: every offer accepted");
            let tally = world.index.objects.len();
            assert_eq!(tally, accepted, "seed {seed}: tally");
        }
    }
}

// covers: REQ-LOSS-002
#[test]
fn a_missing_copy_is_revived_only_by_a_check_that_began_later() {
    let mut record = ObjectRecord::new(object(1), ByteCount(5), None);
    let check = |outcome, at| Fact::Checked {
        object: object(1),
        place: place(1),
        outcome,
        at: TimeMs(at),
    };
    record.apply(&check(CheckOutcome::Missing, 100));
    record.apply(&check(CheckOutcome::Intact, 90));
    assert_eq!(
        record.copy_at(place(1)),
        Some(CopyState::Missing { at: TimeMs(100) })
    );
    record.apply(&check(CheckOutcome::Intact, 100));
    assert_eq!(
        record.copy_at(place(1)),
        Some(CopyState::Missing { at: TimeMs(100) })
    );
    record.apply(&check(CheckOutcome::Intact, 101));
    assert_eq!(
        record.copy_at(place(1)),
        Some(CopyState::Verified { at: TimeMs(101) })
    );
    record.apply(&Fact::Accepted {
        object: object(1),
        size: ByteCount(9),
        derived_from: None,
        foreign: Vec::new(),
    });
    assert_eq!(
        record.size,
        ByteCount(5),
        "a second acceptance changes nothing"
    );
}

// covers: REQ-LOSS-003
#[test]
fn a_place_away_or_silent_never_makes_a_copy_missing() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    bench.settle(200);
    assert!(bench.has_event(|event| matches!(event, EventKind::Receipt { first: true, .. })));
    let check = |kind: &WishKind| matches!(kind, WishKind::Check { .. });
    bench.tick_at(bench.now + 40 * DAY_MS);
    for _ in 0..50 {
        if bench.pending.iter().any(|wish| check(&wish.kind)) {
            break;
        }
        let Some(wish) = bench.take(|kind| !matches!(kind, WishKind::Check { .. })) else {
            break;
        };
        let answer = bench.good_answer(&wish).unwrap();
        bench.answer(&wish, answer);
    }
    let wish = bench.take(check).expect("a check falls due");
    bench.answer(&wish, WishAnswer::Failed(WishFailure::Unreachable));
    let silent = bench.take(check);
    if let Some(wish) = silent {
        bench.tick_at(wish.deadline.0);
    }
    bench.settle(400);
    let missing = bench.events.iter().any(|event| match event {
        EventKind::Committed { facts, .. } => facts.iter().any(|fact| {
            matches!(
                fact,
                Fact::Checked {
                    outcome: CheckOutcome::Missing,
                    ..
                }
            )
        }),
        _ => false,
    });
    assert!(!missing, "no place said not found, so nothing is missing");
}

// covers: REQ-LOSS-004
#[test]
fn a_removed_copy_stays_removed_whatever_is_read_later() {
    let mut record = ObjectRecord::new(object(1), ByteCount(5), None);
    let place_one = place(1);
    record.apply(&Fact::Stored {
        object: object(1),
        place: place_one,
        at: TimeMs(5),
    });
    record.apply(&Fact::Removed {
        object: object(1),
        place: place_one,
    });
    record.apply(&Fact::Stored {
        object: object(1),
        place: place_one,
        at: TimeMs(50),
    });
    record.apply(&Fact::Checked {
        object: object(1),
        place: place_one,
        outcome: CheckOutcome::Intact,
        at: TimeMs(60),
    });
    assert_eq!(record.copy_at(place_one), Some(CopyState::Removed));
}

// Deliberate break: in crates/smriti-core/src/model/object.rs, `copy_seen` drops the copy
// record when a check finds it missing, instead of keeping it as missing:
//   after "let Some(new_at) = state.at() else {...};" insert
//   "if matches!(state, CopyState::Missing { .. }) {
//        self.copies.retain(|c| c.place != place); return; }"
// Result recorded in docs/deliberate-breaks.md.

// covers: REQ-LOSS-006
#[test]
fn a_check_of_a_place_records_damaged_and_missing_copies_at_once() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    for n in 1..=6 {
        bench.step(Command::Accept(incoming(n)));
    }
    bench.settle(5_000);
    let asked = bench.now + 1;
    assert_eq!(
        bench.step(Command::CheckPlace(place(3))).answer,
        Answer::Taken
    );
    let (damaged, missing) = (object(1), object(2));
    let (mut saw_damaged, mut saw_missing, mut checks_there) = (false, false, 0);
    for _ in 0..5_000 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        let answer = match wish.kind {
            WishKind::Check { place: at, object } if at == place(3) => {
                checks_there += 1;
                if object == damaged {
                    Some(WishAnswer::Hashed(garbage(1)))
                } else if object == missing {
                    Some(WishAnswer::NotFound)
                } else {
                    bench.good_answer(&wish)
                }
            }
            _ => bench.good_answer(&wish),
        };
        match answer {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
        let state = |object| bench.index.objects[&object].copy_at(place(3));
        saw_damaged |= matches!(
            state(damaged),
            Some(CopyState::Damaged { .. } | CopyState::SetAside)
        );
        saw_missing |= matches!(state(missing), Some(CopyState::Missing { .. }));
    }
    // No time passed for a routine check: the request alone made every copy there due.
    assert!(bench.now < asked + DAY_MS);
    assert!(saw_damaged && saw_missing, "{:?}", bench.failures);
    assert!(
        checks_there >= 6,
        "every copy at the place was read: {checks_there}"
    );
    for n in 3..=6 {
        let copy = bench.index.objects[&object(n)].copy_at(place(3));
        assert!(
            matches!(copy, Some(CopyState::Verified { at }) if at.0 >= asked),
            "{copy:?}"
        );
    }
    let unknown = bench.step(Command::CheckPlace(place(99)));
    assert_eq!(unknown.answer, Answer::Refused(Refused::UnknownPlace));
}
