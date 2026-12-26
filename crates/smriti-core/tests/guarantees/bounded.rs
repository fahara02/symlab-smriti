//! Guarantee 10, Bounded: fixed tables and queues sized at start; a full queue refuses, never
//! grows; the core's memory does not grow with the archive. This file fills every queue, and
//! accepts many objects through a stateless edge while a counting allocator watches the heap.
#![allow(unsafe_code)]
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

use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};

use smriti_core::*;
use support::setup::*;

/// Counts live and peak heap bytes of this test binary.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

// covers: REQ-BOUND-002
#[test]
fn a_full_queue_refuses_and_nothing_passes_its_budget() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    let mut refused = 0;
    for n in 1..=60 {
        let step = bench.step(Command::Accept(incoming(n)));
        if step.answer == Answer::Refused(Refused::QueueFull(WorkClass::New)) {
            refused += 1;
        }
        assert!(bench.archive.queue_len(WorkClass::New) <= 16);
        assert!(bench.archive.window_len() <= 8);
    }
    assert_eq!(
        refused,
        60 - 16 - 8,
        "16 queued, 8 in the window, the rest refused"
    );
    bench.settle(5_000);
    for n in 1..=60 {
        bench.step(Command::Accept(incoming(n)));
        bench.settle(100);
    }
    assert_eq!(
        bench.index.objects.len(),
        60,
        "refused offers come again and are taken"
    );
}

/// Accepts `count` objects through an edge that keeps nothing; the live heap after each
/// thousand.
fn accept_through_a_stateless_edge(count: u64) -> Vec<usize> {
    let mut draft = SettingsDraft::new(writer(1));
    draft.copies_target = 1;
    draft.journal_copies_min = 1;
    let settings = check(&draft);
    let (mut archive, _) = Archive::open(settings, StandHash, TimeMs(0), Epoch(1));
    let mut now = 1;
    let mut wishes: VecDeque<Wish> = VecDeque::new();
    let mut run =
        |archive: &mut Archive<StandHash>, command: Command, wishes: &mut VecDeque<Wish>| {
            now += 1;
            let step = archive.step(TimeMs(now), &command);
            assert!(!matches!(step.answer, Answer::Fault(_)));
            wishes.extend(step.wishes);
        };
    run(&mut archive, Command::Merge(MergeInput::End), &mut wishes);
    for command in declarations(&four_places()) {
        run(&mut archive, command, &mut wishes);
    }
    for spot in four_places() {
        run(
            &mut archive,
            Command::Place(PlaceChange::Attached {
                place: spot.place,
                holder_boot: 1,
            }),
            &mut wishes,
        );
    }
    let mut live = Vec::new();
    for n in 0..count {
        run(&mut archive, Command::Accept(incoming(n)), &mut wishes);
        while let Some(wish) = wishes.pop_front() {
            let answer = match &wish.kind {
                WishKind::Forget { .. } | WishKind::ReadJournals => continue,
                WishKind::Publish { .. } => WishAnswer::Published,
                WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                    WishAnswer::Hashed(*object)
                }
                WishKind::Scan { .. } => WishAnswer::Scanned {
                    objects: Vec::new(),
                    end: true,
                },
                WishKind::Fetch { .. } => WishAnswer::Fetched(None),
                _ => WishAnswer::Done,
            };
            run(
                &mut archive,
                Command::Answer {
                    wish: wish.id,
                    answer,
                },
                &mut wishes,
            );
        }
        if n % 1_000 == 999 {
            live.push(LIVE.load(Ordering::Relaxed));
        }
    }
    live
}

// covers: REQ-BOUND-003
#[test]
fn the_cores_heap_does_not_grow_with_the_objects_accepted() {
    let count = std::env::var("SMRITI_OBJECTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000);
    let before = LIVE.load(Ordering::Relaxed);
    let live = accept_through_a_stateless_edge(count);
    // Every figure counts from the heap before the run, so the three compare: the live heap
    // after the first thousand objects and after the last, and the highest it ever was.
    let first = live[0].saturating_sub(before);
    let last = live.last().unwrap().saturating_sub(before);
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(before);
    let budget = {
        let settings = check(&SettingsDraft::new(writer(1)));
        let (archive, _) = Archive::open(settings, StandHash, TimeMs(0), Epoch(1));
        archive.memory_budget()
    };
    println!(
        "{count} objects: live heap after the first thousand {first} bytes, \
         after the last {last} bytes, \
         peak {peak} bytes; budget with default settings {budget:?}"
    );
    assert!(last <= first + 64 * 1024, "the heap grew: {live:?}");
    assert!(peak < 64 * 1024 * 1024, "peak {peak} bytes");
    assert!(budget.total < 32 * 1024 * 1024);
}

// Deliberate break: in crates/smriti-core/src/plan/queue.rs, a queue grows: in `push`,
// "if self.slots.len() >= self.capacity {" becomes "if false {".
// Result recorded in docs/deliberate-breaks.md.

// covers: REQ-BOUND-004
#[test]
fn copy_check_requests_that_no_check_can_answer_end_and_never_fill_the_queue() {
    // queue_slots_max is 16 here: sixty requests for objects the archive never knew each end
    // when their object leaves the window, so none is refused for a full queue.
    let mut bench = Bench::new(&small_settings(1), &five_places());
    for n in 0..60 {
        let step = bench.step(Command::CheckCopy {
            object: object(10_000 + n),
            place: place(1),
        });
        assert_eq!(step.answer, Answer::Taken, "request {n}");
        bench.settle(50);
    }
    // A request for a copy on a place that goes away ends too.
    bench.step(Command::Accept(incoming(1)));
    bench.settle(400);
    for _ in 0..40 {
        let step = bench.step(Command::CheckCopy {
            object: object(1),
            place: place(2),
        });
        assert_eq!(step.answer, Answer::Taken);
        bench.step(Command::Place(PlaceChange::Away { place: place(2) }));
        bench.settle(50);
        bench.attach(place(2));
        bench.settle(50);
    }
}

/// Sends `count` requests for objects the archive never knew, without letting any settle;
/// true when every one was taken: with 16 slots, 16 fit only when nothing stale is left.
fn requests_fit(bench: &mut Bench, first: u64, count: u64) -> bool {
    (first..first + count).all(|n| {
        let step = bench.step(Command::CheckCopy {
            object: object(n),
            place: place(1),
        });
        step.answer == Answer::Taken
    })
}

// covers: REQ-BOUND-004
#[test]
fn a_late_answer_after_the_place_went_away_and_a_refused_request_leave_nothing_behind() {
    let mut bench = Bench::new(&small_settings(1), &five_places());
    bench.step(Command::Accept(incoming(1)));
    bench.settle(400);
    // (a) The check of the copy at place 2 is in flight when place 2 goes away; its answer
    // comes late.
    let step = bench.step(Command::CheckCopy {
        object: object(1),
        place: place(2),
    });
    assert_eq!(step.answer, Answer::Taken);
    let is_the_check = |kind: &WishKind| {
        if let WishKind::Check {
            place: at,
            object: of,
        } = kind
        {
            *at == place(2) && *of == object(1)
        } else {
            false
        }
    };
    let mut in_flight = None;
    for _ in 0..400 {
        if let Some(wish) = bench.take(is_the_check) {
            in_flight = Some(wish);
            break;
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
    }
    let check = in_flight.expect("the copy's check is asked");
    bench.step(Command::Place(PlaceChange::Away { place: place(2) }));
    let late = bench.answer(&check, WishAnswer::Hashed(object(1)));
    assert!(
        !matches!(late.answer, Answer::Fault(_)),
        "{:?}",
        late.answer
    );
    bench.settle(400);
    assert!(
        requests_fit(&mut bench, 20_000, 16),
        "nothing left after the late answer"
    );
    bench.settle(400);
    // (b) A request refused for a full queue leaves nothing: fill, refuse one, settle, fit again.
    assert!(requests_fit(&mut bench, 30_000, 16));
    let refused = bench.step(Command::CheckCopy {
        object: object(30_016),
        place: place(1),
    });
    assert_eq!(
        refused.answer,
        Answer::Refused(Refused::QueueFull(WorkClass::Person))
    );
    bench.settle(400);
    assert!(
        requests_fit(&mut bench, 40_000, 16),
        "nothing left by the refused request"
    );
}

// covers: REQ-BOUND-004
#[test]
fn a_request_refused_for_a_full_person_queue_while_its_list_has_room_is_kept_nowhere() {
    let mut bench = Bench::new(&small_settings(1), &five_places());
    // The person's queue is filled by other person work (approvals of removals), while no copy
    // check was asked: the request list is empty, with all its room.
    let mut full = false;
    for n in 100..200 {
        let step = bench.step(Command::Decide(Decision::ApproveRemoval {
            object: object(n),
            place: place(1),
        }));
        if step.answer == Answer::Refused(Refused::QueueFull(WorkClass::Person)) {
            full = true;
            break;
        }
        assert_eq!(step.answer, Answer::Taken, "approval {n}");
    }
    assert!(full, "the person's queue filled");
    let refused = bench.step(Command::CheckCopy {
        object: object(50_000),
        place: place(1),
    });
    assert_eq!(
        refused.answer,
        Answer::Refused(Refused::QueueFull(WorkClass::Person))
    );
    // The queue drains: no check of that copy ever comes.
    for _ in 0..4_000 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        let refused_copy = matches!(
            wish.kind,
            WishKind::Check { place: at, object: what } if at == place(1) && what == object(50_000)
        );
        assert!(
            !refused_copy,
            "a refused request was kept and asked: {wish:?}"
        );
        match bench.good_answer(&wish) {
            Some(answer) => {
                bench.answer(&wish, answer);
            }
            None => {
                bench.pending.remove(0);
            }
        }
    }
    // And the list has its full room.
    assert!(
        requests_fit(&mut bench, 60_000, 16),
        "the request list has all its room"
    );
}
