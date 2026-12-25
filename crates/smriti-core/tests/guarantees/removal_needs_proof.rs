//! Guarantee 5, Removal needs proof: a person's approval; witnesses on two other devices, one at
//! another site, held for a duration on the holder's own clock and checked after the hold
//! began; a restart makes a hold unknown; a place that cannot hold is journaled as a witness;
//! nothing is removed from a place that is mostly away. This file races two engines' removals,
//! damages a witness quietly, restarts a holder, and refuses weaker rules.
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

use std::collections::BTreeMap;

use smriti_core::*;
use support::index::Index;
use support::setup::*;
use support::world::{Config, World};

fn three_copies(spots: Vec<Spot>) -> Bench {
    let mut bench = Bench::new(&small_settings(1), &spots);
    bench.step(Command::Accept(incoming(1)));
    bench.settle(400);
    let record = &bench.index.objects[&object(1)];
    assert_eq!(
        valid_count(
            record,
            &bench.index.places,
            DomainLevel::Device,
            TimeMs(bench.now)
        ),
        3
    );
    bench
}

fn approve(bench: &mut Bench, at: u8) -> Step {
    bench.step(Command::Decide(Decision::ApproveRemoval {
        object: object(1),
        place: place(at),
    }))
}

/// Answers every wish well except those `hold_back` keeps; at most `rounds`.
fn run_except(bench: &mut Bench, rounds: usize, hold_back: impl Fn(&WishKind) -> bool) {
    for _ in 0..rounds {
        let Some(index) = bench.pending.iter().position(|wish| !hold_back(&wish.kind)) else {
            return;
        };
        let wish = bench.pending[index].clone();
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(index);
            }
        }
    }
}

fn is_remove(kind: &WishKind) -> bool {
    matches!(kind, WishKind::Remove { .. })
}

// covers: REQ-REMOVE-001
#[test]
fn without_two_other_devices_one_at_another_site_nothing_is_removed() {
    let mut draft = small_settings(1);
    draft.copies_target = 2;
    let mut bench = Bench::new(&draft, &five_places());
    bench.step(Command::Accept(incoming(1)));
    bench.settle(400);
    approve(&mut bench, 1);
    run_except(&mut bench, 400, is_remove);
    assert!(
        bench.take(is_remove).is_none(),
        "two copies are not enough to remove one"
    );
    assert!(
        bench
            .failures
            .iter()
            .any(|failure| matches!(failure, Failure::RemovalWaiting { .. }))
    );
}

// covers: REQ-REMOVE-001, REQ-REMOVE-002
#[test]
fn a_removal_runs_with_held_and_freshly_checked_witnesses_inside_their_holds() {
    let mut bench = three_copies(five_places());
    approve(&mut bench, 1);
    let mut held: Vec<(PlaceId, u64)> = Vec::new();
    let mut checked_after_hold: Vec<PlaceId> = Vec::new();
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        match &wish.kind {
            WishKind::Hold { place, .. } => held.push((*place, bench.now)),
            WishKind::Check { place, .. } if held.iter().any(|(at, _)| at == place) => {
                checked_after_hold.push(*place);
            }
            WishKind::Remove {
                place, not_after, ..
            } => {
                assert_eq!(*place, support::setup::place(1));
                assert!(held.len() >= 2, "two holds before the removal");
                for (witness, _) in &held {
                    assert!(
                        checked_after_hold.contains(witness),
                        "{witness:?} checked after its hold"
                    );
                }
                let earliest = held.iter().map(|(_, sent)| *sent).min().unwrap();
                let draft = small_settings(1);
                assert!(not_after.0 <= earliest + draft.hold_ms - draft.hold_margin_ms);
                bench.answer(&wish, WishAnswer::Removed);
                bench.settle(100);
                assert_eq!(
                    bench.index.objects[&object(1)].copy_at(support::setup::place(1)),
                    Some(CopyState::Removed)
                );
                return;
            }
            _ => {}
        }
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
    }
    panic!("no removal");
}

// covers: REQ-REMOVE-001
#[test]
fn a_quietly_damaged_witness_stops_the_removal() {
    let mut bench = three_copies(five_places());
    for n in [4, 5] {
        bench.step(Command::Place(PlaceChange::Away { place: place(n) }));
    }
    approve(&mut bench, 1);
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        assert!(!is_remove(&wish.kind), "removed with a damaged witness");
        let answer = match &wish.kind {
            WishKind::Check { place, object } if *place == support::setup::place(3) => {
                let _ = object;
                WishAnswer::Hashed(garbage(3))
            }
            WishKind::ReadBack { place, .. } if *place == support::setup::place(3) => {
                WishAnswer::Hashed(garbage(4))
            }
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
}

// covers: REQ-REMOVE-003
#[test]
fn a_holder_restart_makes_its_hold_unknown_and_the_removal_waits_for_a_fresh_one() {
    let mut bench = three_copies(five_places());
    approve(&mut bench, 1);
    run_except(&mut bench, 400, is_remove);
    let remove = bench
        .pending
        .iter()
        .find(|wish| is_remove(&wish.kind))
        .cloned()
        .expect("asked");
    bench.boot = 2;
    let step = bench.attach(place(3));
    assert!(
        step.failures
            .contains(&Failure::HoldUnknown { place: place(3) })
    );
    assert!(
        step.wishes
            .iter()
            .any(|wish| wish.kind == WishKind::Forget { wish: remove.id }),
        "the removal asked under the old hold is forgotten"
    );
    let late = bench.step(Command::Answer {
        wish: remove.id,
        answer: WishAnswer::Removed,
    });
    assert_eq!(late.answer, Answer::Refused(Refused::UnknownWish));
    let mut fresh_hold = false;
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        if let WishKind::Hold { place, .. } = wish.kind {
            fresh_hold |= place == support::setup::place(3);
        }
        if is_remove(&wish.kind) {
            assert!(
                fresh_hold,
                "the removal waited for a fresh hold at the restarted place"
            );
            return;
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
    panic!("the removal never came back");
}

// covers: REQ-REMOVE-004
#[test]
fn a_witness_that_cannot_hold_is_journaled_before_the_removal() {
    let spots: Vec<Spot> = five_places()
        .into_iter()
        .map(|spot| Spot {
            can_hold: false,
            ..spot
        })
        .collect();
    let mut bench = three_copies(spots);
    approve(&mut bench, 1);
    run_except(&mut bench, 400, is_remove);
    assert!(bench.take(is_remove).is_some(), "the removal is asked");
    let witnessed = bench.events.iter().any(|event| match event {
        EventKind::Committed { facts, .. } => facts
            .iter()
            .any(|fact| matches!(fact, Fact::Witnessed { .. })),
        _ => false,
    });
    assert!(
        witnessed,
        "witnesses committed before the removal was asked"
    );
    assert!(
        !bench
            .pending
            .iter()
            .any(|wish| matches!(wish.kind, WishKind::Hold { .. }))
    );
}

// covers: REQ-REMOVE-005
#[test]
fn removal_from_a_place_mostly_away_is_refused_and_weaker_rules_do_not_check() {
    let mut spots = four_places();
    spots[3].offline_only = true;
    let mut bench = Bench::new(&small_settings(1), &spots);
    let step = approve(&mut bench, 4);
    assert_eq!(step.answer, Answer::Refused(Refused::OfflineOnly));
    let mut weak = small_settings(1);
    weak.removal_devices_min = 1;
    assert!(Settings::check(&weak).is_err());
    let mut weak = small_settings(1);
    weak.removal_other_sites_min = 0;
    assert!(Settings::check(&weak).is_err());
}

/// A second engine on the same places, answered by the world's places and its own index.
struct Engine {
    archive: Archive<StandHash>,
    index: Index,
    pending: Vec<Wish>,
}

impl Engine {
    fn replay(world: &World, engine: u8, epoch: u32) -> Engine {
        let mut draft = world.cfg.settings.clone();
        draft.writer = writer(engine);
        let (archive, _) = Archive::open(check(&draft), StandHash, world.host_now(), Epoch(epoch));
        let mut this = Engine {
            archive,
            index: Index::default(),
            pending: Vec::new(),
        };
        for round in world.journal_rounds() {
            this.step(world, Command::Merge(round));
        }
        this.step(world, Command::Merge(MergeInput::End));
        for store in &world.stores {
            let (place, holder_boot) = (store.id(), store.boot);
            this.step(
                world,
                Command::Place(PlaceChange::Attached { place, holder_boot }),
            );
        }
        this
    }

    fn step(&mut self, world: &World, command: Command) -> Step {
        let step = self.archive.step(world.host_now(), &command);
        assert!(!matches!(step.answer, Answer::Fault(_)));
        self.index.take_step(&step);
        for wish in &step.wishes {
            match wish.kind {
                WishKind::Forget { wish: gone } => self.pending.retain(|kept| kept.id != gone),
                WishKind::ReadJournals => {}
                _ => self.pending.push(wish.clone()),
            }
        }
        step
    }

    /// Answers one wish other than a removal; false when none is left.
    fn work(&mut self, world: &mut World) -> bool {
        let Some(index) = self.pending.iter().position(|wish| !is_remove(&wish.kind)) else {
            return false;
        };
        let wish = self.pending.remove(index);
        let answer = match &wish.kind {
            WishKind::Fetch { object } => {
                WishAnswer::Fetched(self.index.objects.get(object).cloned())
            }
            WishKind::Scan {
                order,
                after,
                limit,
                as_of,
                at_places,
            } => self.index.scan(
                &world.cfg.settings,
                (*order, *after, *limit, *as_of),
                at_places,
            ),
            _ => world.carry_out(&wish).unwrap(),
        };
        world.now += 5;
        self.step(
            world,
            Command::Answer {
                wish: wish.id,
                answer,
            },
        );
        true
    }

    fn remove(&mut self, world: &mut World) -> Option<WishAnswer> {
        let index = self.pending.iter().position(|wish| is_remove(&wish.kind))?;
        let wish = self.pending.remove(index);
        let answer = world.carry_out(&wish).unwrap();
        self.step(
            world,
            Command::Answer {
                wish: wish.id,
                answer: answer.clone(),
            },
        );
        Some(answer)
    }
}

// covers: REQ-REMOVE-006
#[test]
fn two_engines_racing_to_remove_never_leave_fewer_copies_than_the_rule() {
    let mut world = World::new(Config::calm(11, five_places(), 1));
    world.start();
    world.offer(1);
    world.run_until(5 * DAY_MS);
    world.archive = None;
    let holders: Vec<u8> = (1..=5)
        .filter(|n| world.stores[usize::from(*n) - 1].intact(object(1)))
        .collect();
    assert_eq!(holders, vec![1, 2, 3], "the object lies on three devices");
    let mut first = Engine::replay(&world, 1, 2);
    let mut second = Engine::replay(&world, 2, 1);
    first.step(
        &world,
        Command::Decide(Decision::ApproveRemoval {
            object: object(1),
            place: place(1),
        }),
    );
    second.step(
        &world,
        Command::Decide(Decision::ApproveRemoval {
            object: object(1),
            place: place(2),
        }),
    );
    for _ in 0..2_000 {
        let busy = first.work(&mut world) | second.work(&mut world);
        if !busy {
            break;
        }
    }
    let answers = [first.remove(&mut world), second.remove(&mut world)];
    assert!(
        answers.iter().all(Option::is_some),
        "both engines asked to remove: {answers:?}"
    );
    let left = world
        .stores
        .iter()
        .filter(|store| store.intact(object(1)))
        .count();
    assert!(left >= 2, "{left} copies left: {answers:?}");
    assert!(
        answers.contains(&Some(WishAnswer::Failed(WishFailure::Refused))),
        "a hold refused one of the racing removals: {answers:?}"
    );
}

// Deliberate break: in crates/smriti-core/src/archive/removal.rs, skip the hold: in
// `next_witness_step`, "if can_hold && !hold_in_force(st, witness.hold) {" becomes
// "if false && can_hold && !hold_in_force(st, witness.hold) {".
// Result recorded in docs/deliberate-breaks.md.

fn is_append(kind: &WishKind) -> bool {
    matches!(kind, WishKind::AppendJournal { .. })
}

// covers: REQ-REMOVE-007
#[test]
fn no_remove_leaves_before_the_facts_it_rests_on_are_durable() {
    let mut bench = three_copies(five_places());
    approve(&mut bench, 1);
    // Every wish is answered well; from the first hold on, the journal's answers are held
    // back: the witnesses are held and checked, and the facts of their checks wait.
    let mut held: Vec<PlaceId> = Vec::new();
    let mut checked_after_hold: Vec<PlaceId> = Vec::new();
    for _ in 0..400 {
        let holding_back = !held.is_empty();
        let Some(index) = bench
            .pending
            .iter()
            .position(|wish| !(holding_back && is_append(&wish.kind)))
        else {
            break;
        };
        let wish = bench.pending[index].clone();
        assert!(
            !is_remove(&wish.kind),
            "a Remove left while the facts it rests on were not yet durable"
        );
        match &wish.kind {
            WishKind::Hold { place, .. } => held.push(*place),
            WishKind::Check { place, .. } if held.contains(place) => {
                checked_after_hold.push(*place);
            }
            _ => {}
        }
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(index);
            }
        }
    }
    assert!(held.len() >= 2, "the witnesses were held: {held:?}");
    for witness in &held {
        assert!(
            checked_after_hold.contains(witness),
            "{witness:?} checked after its hold"
        );
    }
    assert!(
        bench.pending.iter().any(|wish| is_append(&wish.kind)),
        "facts were waiting for the journal"
    );
    // The journal answers: now the removal leaves, while the holds still run.
    run_except(&mut bench, 400, is_remove);
    let remove = bench
        .pending
        .iter()
        .find(|wish| is_remove(&wish.kind))
        .cloned()
        .expect("the removal leaves once its facts are durable");
    let WishKind::Remove { not_after, .. } = remove.kind else {
        panic!("not a Remove: {remove:?}");
    };
    assert!(
        not_after.0 > bench.now,
        "the holds still run when it leaves"
    );
}

// covers: REQ-REMOVE-008
#[test]
fn a_copy_another_removal_counts_on_as_its_witness_is_not_removed_until_that_removal_ends() {
    // Places that cannot hold: a witness is protected by its journaled record alone.
    let spots: Vec<Spot> = five_places()
        .into_iter()
        .map(|spot| Spot {
            can_hold: false,
            ..spot
        })
        .collect();
    let mut draft = small_settings(1);
    draft.copies_target = 4;
    let mut bench = Bench::new(&draft, &spots);
    bench.step(Command::Accept(incoming(1)));
    bench.settle(400);
    // Removal A runs up to its Remove, which stays unanswered.
    approve(&mut bench, 1);
    run_except(&mut bench, 400, is_remove);
    let first = bench.take(is_remove).expect("removal A is asked");
    let witness = bench.index.objects[&object(1)]
        .witnesses
        .iter()
        .find(|(_, removal)| *removal == place(1))
        .map(|(witness, _)| *witness)
        .expect("removal A has a journaled witness");
    // Removal B of A's witness copy: refused while A is open.
    bench.step(Command::Decide(Decision::ApproveRemoval {
        object: object(1),
        place: witness,
    }));
    run_except(&mut bench, 400, is_remove);
    let removes_witness =
        |wish: &Wish| matches!(wish.kind, WishKind::Remove { place, .. } if place == witness);
    assert!(
        !bench.pending.iter().any(removes_witness),
        "the copy at {witness:?} was asked to go while removal A counts on it"
    );
    assert_ne!(
        bench.index.objects[&object(1)].copy_at(witness),
        Some(CopyState::Removed)
    );
    // A ends: now B may start.
    bench.answer(&first, WishAnswer::Removed);
    run_except(&mut bench, 400, is_remove);
    assert_eq!(
        bench.index.objects[&object(1)].copy_at(place(1)),
        Some(CopyState::Removed)
    );
    assert!(
        bench.pending.iter().any(removes_witness),
        "removal B starts once removal A has ended"
    );
}

// covers: REQ-REMOVE-009
#[test]
fn a_hold_taken_again_needs_a_fresh_check_before_the_removal() {
    let mut bench = three_copies(five_places());
    approve(&mut bench, 1);
    run_except(&mut bench, 400, is_remove);
    assert!(
        bench.pending.iter().any(|wish| is_remove(&wish.kind)),
        "asked"
    );
    // The holder restarts: its hold is unknown, and the old check must not count again.
    bench.boot = 2;
    let _restart = bench.attach(place(3));
    let mut fresh_hold = false;
    let mut checked_after_fresh_hold = false;
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        match wish.kind {
            WishKind::Hold { place, .. } if place == support::setup::place(3) => {
                fresh_hold = true;
                checked_after_fresh_hold = false;
            }
            WishKind::Check { place, .. } if place == support::setup::place(3) && fresh_hold => {
                checked_after_fresh_hold = true;
            }
            WishKind::Remove { .. } => {
                assert!(fresh_hold, "the removal waited for a fresh hold");
                assert!(
                    checked_after_fresh_hold,
                    "the witness was checked again after its hold was taken again"
                );
                return;
            }
            _ => {}
        }
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
    }
    panic!("the removal never came back");
}

// covers: REQ-REMOVE-009
#[test]
fn a_hold_that_ran_out_needs_a_fresh_check_before_the_removal() {
    let mut bench = three_copies(five_places());
    approve(&mut bench, 1);
    // The first witness is held and checked; then every other place goes away, so the removal
    // waits for its other witness while the first one's hold runs out. No restart, only time.
    let mut first = None;
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        let answer = bench.good_answer(&wish);
        match answer {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
        if let WishKind::Check { place, .. } = wish.kind {
            first = Some(place);
            break;
        }
    }
    let first = first.expect("a witness is checked");
    let away: Vec<PlaceId> = (2..=5).map(place).filter(|other| *other != first).collect();
    for other in &away {
        let _away = bench.step(Command::Place(PlaceChange::Away { place: *other }));
    }
    let end = bench.now + bench.draft.hold_ms + 1;
    while bench.now < end {
        let _tick = bench.tick_at(bench.now + 10_000);
        run_except(&mut bench, 400, is_remove);
    }
    for other in &away {
        let _back = bench.attach(*other);
    }
    // The first witness, held again, must be checked again after that hold, before the Remove.
    let mut held_again = false;
    let mut checked_again = false;
    for _ in 0..400 {
        let Some(wish) = bench.pending.first().cloned() else {
            let _tick = bench.tick_at(bench.now + 3_600_000);
            continue;
        };
        match wish.kind {
            WishKind::Hold { place, .. } if place == first => {
                held_again = true;
                checked_again = false;
            }
            WishKind::Check { place, .. } if place == first && held_again => {
                checked_again = true;
            }
            WishKind::Remove { .. } => {
                assert!(
                    held_again,
                    "the removal waited for a fresh hold at {first:?}"
                );
                assert!(
                    checked_again,
                    "witness {first:?} was not checked again after its hold ran out"
                );
                return;
            }
            _ => {}
        }
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
    }
    panic!(
        "the removal never came back: first {first:?}, failures {:?}, events {:?}",
        &bench.failures[bench.failures.len().saturating_sub(6)..],
        &bench.events[bench.events.len().saturating_sub(6)..]
    );
}
