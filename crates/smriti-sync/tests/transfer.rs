//! Attack tests of the transfer's promises: no byte is taken unverified and no object accepted
//! unless its whole SHA-256 is its id; the same bytes are never sent twice; a cut costs only
//! the pieces in flight. Deliberate breaks are at the end.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::print_stdout,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results,
    clippy::let_underscore_must_use,
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::float_arithmetic
)]

mod support;

use smriti_core::ObjectId;
use smriti_sync::*;
use support::*;

fn small_pieces() -> TransferConfig {
    {
        let mut value = TransferConfig::default();
        value.piece_min = 1024;
        value.window = 4;
        value.resend_after_ms = 500;
        value
    }
}

fn moving(seed: u64, count: u64, size_max: u32) -> (Engine, Engine, Vec<ObjectId>) {
    let shape = Overlap {
        common: 50,
        only_a: count,
        common_size: 16,
        size_max,
        ..Overlap::default()
    };
    let (a, b) = engines(seed, shape);
    let ids: Vec<ObjectId> = a.objects.keys().copied().collect();
    (a, b, ids)
}

// covers: REQ-SYNC-008
#[test]
fn pieces_changed_on_the_line_are_never_written_and_objects_arrive_whole() {
    let (a, mut b, ids) = moving(1, 30, 20_000);
    let faults = Faults {
        forge_ppm: 100_000,
        damage_ppm: 50_000,
        ..Faults::calm()
    };
    let report = pull_over(&a, &mut b, &ids, (faults, 1), (small_pieces(), 4, 5));
    println!("{report:?}");
    assert_eq!(report.unverified_bytes_written, 0);
    assert!(report.pieces_refused > 0, "the line changed pieces");
    assert_eq!(report.accepted, ids.len() as u64);
}

// covers: REQ-SYNC-008
#[test]
fn a_source_whose_copy_is_damaged_is_never_accepted() {
    let (mut a, mut b, ids) = moving(2, 6, 5_000);
    let rotten = ids[2];
    a.rotten.insert(rotten);
    let report = pull_over(
        &a,
        &mut b,
        &ids,
        (Faults::calm(), 2),
        (small_pieces(), 2, 2),
    );
    assert_eq!(report.accepted, ids.len() as u64 - 1);
    assert_eq!(report.rejected, 2, "tried twice, refused twice");
    assert!(b.entry(&rotten).is_none());
}

// covers: REQ-SYNC-008
#[test]
fn transient_read_faults_at_the_source_are_caught_piece_by_piece() {
    let (mut a, mut b, ids) = moving(3, 20, 30_000);
    a.flaky_ppm = 2_000;
    let report = pull_over(
        &a,
        &mut b,
        &ids,
        (Faults::calm(), 3),
        (small_pieces(), 4, 8),
    );
    assert_eq!(report.unverified_bytes_written, 0);
    assert_eq!(report.accepted, ids.len() as u64);
}

// covers: REQ-SYNC-009
#[test]
fn a_line_that_repeats_frames_never_makes_the_sender_send_a_piece_twice() {
    let (a, mut b, ids) = moving(4, 20, 30_000);
    let faults = Faults {
        repeat_ppm: 500_000,
        ..Faults::calm()
    };
    let config = {
        let mut value = small_pieces();
        value.resend_after_ms = 1_000_000;
        value
    };
    let report = pull_over(&a, &mut b, &ids, (faults, 4), (config, 4, 1));
    let needed: u64 = ids
        .iter()
        .map(|id| u64::from(config.shape(u64::from(a.objects[id].size)).unwrap().pieces))
        .sum();
    println!("{report:?}");
    assert!(report.replays_refused > 0, "the line repeated requests");
    assert_eq!(report.pieces_sent, needed, "each piece sent once");
    assert_eq!(report.piece_bytes_sent, report.needed_bytes);
    assert_eq!(report.accepted, ids.len() as u64);
}

// covers: REQ-SYNC-010
#[test]
fn a_cut_in_the_middle_costs_only_the_pieces_in_flight() {
    let (a, mut b, ids) = moving(5, 1, 0);
    let big = Overlap {
        common: 0,
        only_a: 1,
        size_max: 400_000,
        common_size: 0,
        ..Overlap::default()
    };
    let (a2, _) = engines(55, big);
    let ids2: Vec<ObjectId> = a2.objects.keys().copied().collect();
    let _ = (a, &ids);
    let size = u64::from(a2.objects[&ids2[0]].size);
    let faults = Faults {
        bytes_per_ms: 100,
        cut_every_ms: 1_500,
        cut_ms: 600,
        ..Faults::calm()
    };
    let config = small_pieces();
    let report = pull_over(&a2, &mut b, &ids2, (faults, 5), (config, 1, 1));
    println!("size {size}: {report:?}");
    assert_eq!(report.accepted, 1);
    let piece = u64::from(config.shape(size).unwrap().piece_size);
    let cuts = report.elapsed_ms / 1_500 + 1;
    // Never from the start again: what is sent past the size is at most the window per cut.
    assert!(
        report.piece_bytes_sent <= size + cuts * u64::from(config.window) * piece,
        "sent {} for {size}",
        report.piece_bytes_sent
    );
    assert!(report.piece_bytes_sent < 2 * size);
}

// covers: REQ-SYNC-009
#[test]
fn an_object_the_receiver_holds_is_never_pulled() {
    let shape = Overlap {
        common: 200,
        only_a: 30,
        only_b: 10,
        lacking_b: 5,
        conflicts: 5,
        size_max: 4_000,
        common_size: 100,
    };
    let (a, b) = engines(6, shape);
    let (asker, _) = compare_over(&a, &b, (Faults::calm(), 6), CompareConfig::default());
    let difference = classify(asker.found());
    for object in difference
        .missing_here
        .iter()
        .chain(&difference.lacking_here)
    {
        let mine = b.entry(object);
        assert!(mine.is_none_or(|e| e.state.presence != smriti_core::Presence::Held));
    }
    assert_eq!(difference.missing_here.len(), 30);
    assert!(
        difference
            .manifests_differ
            .iter()
            .all(|o| b.entry(o).is_some())
    );
}

// covers: REQ-SYNC-008
#[test]
fn a_header_whose_piece_size_is_not_the_agreed_one_is_refused() {
    let mut puller = Puller::new(ObjectId([1; 32]), small_pieces());
    let mut requests = 0;
    let frames = puller.poll(0, &mut requests);
    assert!(matches!(frames[0], Frame::Open { .. }));
    let header = Header {
        request: 1,
        object: ObjectId([1; 32]),
        size: 10_000,
        piece_size: 4096,
        root: [0; 32],
    };
    let effects = puller.on_frame(&Frame::Header(header));
    assert_eq!(
        effects,
        vec![Effect::End(Verdict::Rejected(Rejection::BadHeader))]
    );
}

// Deliberate breaks (see docs/deliberate-breaks.md):
// - `transfer.rs`: a piece is taken without its proof. Caught by
//   `pieces_changed_on_the_line_are_never_written_and_objects_arrive_whole` and
//   `transient_read_faults_at_the_source_are_caught_piece_by_piece`.
// - `transfer.rs`: the whole SHA-256 is not compared. Caught by
//   `a_source_whose_copy_is_damaged_is_never_accepted`.
// - `transfer.rs`: the sender serves every request, seen or not. Caught by
//   `a_line_that_repeats_frames_never_makes_the_sender_send_a_piece_twice`.
// - `transfer.rs`: after a piece times out, the receiver starts again from piece 0. Caught
//   by `a_cut_in_the_middle_costs_only_the_pieces_in_flight`.
