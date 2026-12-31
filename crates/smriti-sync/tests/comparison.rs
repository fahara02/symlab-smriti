//! Attack tests of the comparison's promises: it finds exactly the difference, it costs about
//! the difference and not the archive, it stays within its memory budget, and it never mixes
//! two snapshots. Deliberate breaks are at the end.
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
    clippy::float_arithmetic,
    missing_docs,
    unused_results,
    clippy::let_underscore_must_use,
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

mod support;

use std::collections::BTreeSet;

use smriti_core::{CompareEntry, CompareState, ObjectId, Presence};
use smriti_sync::*;
use support::*;

fn overlap(common: u64, only_a: u64, only_b: u64) -> Overlap {
    Overlap {
        common,
        only_a,
        only_b,
        common_size: 16,
        size_max: 64,
        ..Overlap::default()
    }
}

fn found_set(asker: &Asker) -> BTreeSet<Found> {
    asker.found().iter().copied().collect()
}

// covers: REQ-SYNC-003, REQ-SYNC-011
#[test]
fn every_difference_from_none_to_thousands_is_found_exactly() {
    let cases = [
        (2_000, 0, 0, 0, 0),
        (2_000, 1, 0, 0, 0),
        (2_000, 0, 1, 0, 0),
        (5_000, 7, 5, 3, 2),
        (20_000, 300, 200, 50, 20),
        (10_000, 2_500, 2_500, 100, 100),
        (0, 1_000, 0, 0, 0),
    ];
    for (seed, (common, a, b, lacking, conflicts)) in cases.into_iter().enumerate() {
        let shape = Overlap {
            lacking_b: lacking,
            conflicts,
            ..overlap(common, a, b)
        };
        let (ea, eb) = engines(seed as u64 + 1, shape);
        let (asker, _) = compare_over(
            &ea,
            &eb,
            (Faults::calm(), seed as u64),
            CompareConfig::default(),
        );
        assert_eq!(asker.end(), Some(CompareEnd::Decoded));
        assert_eq!(found_set(&asker), true_difference(&ea, &eb), "case {seed}");
        let difference = classify(asker.found());
        assert_eq!(difference.missing_here.len() as u64, a);
        assert_eq!(difference.missing_there.len() as u64, b);
        assert_eq!(difference.lacking_here.len() as u64, lacking);
        assert_eq!(difference.manifests_differ.len() as u64, conflicts);
        assert!(difference.missing_here.windows(2).all(|w| w[0] < w[1]));
    }
}

// covers: REQ-SYNC-004
#[test]
fn the_cells_on_the_line_follow_the_difference_not_the_archive() {
    let mut rows = Vec::new();
    for (common, d) in [
        (1_000, 10),
        (200_000, 10),
        (200_000, 100),
        (200_000, 1_000),
        (50_000, 5_000),
    ] {
        let (ea, eb) = engines(d + common, overlap(common, d / 2, d - d / 2));
        let (asker, report) = compare_over(&ea, &eb, (Faults::calm(), d), CompareConfig::default());
        assert_eq!(found_set(&asker), true_difference(&ea, &eb));
        let taken = report.stats.cells_taken as f64 / d as f64;
        let sent = report.teller.cells_sent as f64 / d as f64;
        let bytes = (report.bytes_ab + report.bytes_ba) as f64 / d as f64;
        println!(
            concat!(
                "N {common:>7} d {d:>5}: cells to decode {taken:.2}/d, ",
                "cells sent {sent:.2}/d, {bytes:.0} bytes/d, wants {}"
            ),
            report.stats.wants,
            common = common,
            d = d,
            taken = taken,
            sent = sent,
            bytes = bytes
        );
        // About 1.35 to 1.75 cells per difference decode it (the paper's bound), and the wants
        // overshoot by at most half; small differences pay the first want of 4 cells.
        assert!(
            report.stats.cells_taken <= d * 2 + 8,
            "{taken:.2} cells per difference"
        );
        assert!(
            report.teller.cells_sent <= d * 3 + 16,
            "{sent:.2} cells sent per difference"
        );
        rows.push((common, d, report.teller.cells_sent));
    }
    // The same difference in an archive 200 times larger costs about the same cells.
    let small = rows[0].2 as f64;
    let large = rows[1].2 as f64;
    assert!(large <= small * 2.0 + 8.0, "{large} against {small}");
    let none = engines(3, overlap(100_000, 0, 0));
    let (_, report) = compare_over(
        &none.0,
        &none.1,
        (Faults::calm(), 3),
        CompareConfig::default(),
    );
    println!(
        "N 100000 d 0: {} cells, {} bytes",
        report.teller.cells_sent,
        report.bytes_ab + report.bytes_ba
    );
    assert!(report.teller.cells_sent <= 4);
}

// covers: REQ-SYNC-005
#[test]
fn a_difference_larger_than_the_budget_splits_and_never_holds_more_than_the_budget() {
    let config = {
        let mut value = CompareConfig::default();
        value.cells_max = 256;
        value
    };
    let (ea, eb) = engines(11, overlap(5_000, 1_500, 1_000));
    let (asker, report) = compare_over(&ea, &eb, (Faults::calm(), 11), config);
    assert_eq!(asker.end(), Some(CompareEnd::Decoded));
    assert_eq!(found_set(&asker), true_difference(&ea, &eb));
    assert!(report.stats.splits > 0);
    assert!(
        report.stats.peak_cells <= 256,
        "held {} cells",
        report.stats.peak_cells
    );
    println!(
        "budget 256, d 2500: {} splits, peak {} cells",
        report.stats.splits, report.stats.peak_cells
    );

    let tight = {
        let mut value = CompareConfig::default();
        value.cells_max = 64;
        value.part_bits_max = 2;
        value
    };
    let (asker, _) = compare_over(&ea, &eb, (Faults::calm(), 12), tight);
    assert_eq!(asker.end(), Some(CompareEnd::TooManyDifferences));
    assert!(
        asker.found().is_empty(),
        "a comparison that could not decode names nothing"
    );
}

/// A source whose set changes after a number of passes.
struct Changing {
    before: Engine,
    after: Engine,
    passes: std::cell::Cell<u32>,
    change_at: u32,
}

impl ElementSource for Changing {
    fn snapshot(&self) -> [u8; 32] {
        if self.passes.get() >= self.change_at {
            self.after.snapshot()
        } else {
            self.before.snapshot()
        }
    }
    fn visit(&self, part: Part, visitor: &mut dyn FnMut(&CompareEntry)) {
        let pass = self.passes.get();
        self.passes.set(pass + 1);
        if pass >= self.change_at {
            self.after.visit(part, visitor)
        } else {
            self.before.visit(part, visitor)
        }
    }
}

// covers: REQ-SYNC-006
#[test]
fn a_set_that_changes_during_the_comparison_starts_it_again_and_never_mixes() {
    let (ea, eb) = engines(21, overlap(3_000, 400, 300));
    let (ea2, _) = engines(21, overlap(3_000, 401, 300));
    let changing = Changing {
        before: ea,
        after: ea2,
        passes: std::cell::Cell::new(0),
        change_at: 3,
    };
    let mut asker = Asker::new(CompareConfig::default(), 99);
    let mut teller = Teller::default();
    let mut rounds = 0;
    while asker.end().is_none() {
        rounds += 1;
        assert!(rounds < 10_000);
        let Some(want) = asker.poll(rounds, &eb) else {
            continue;
        };
        for symbols in teller.answer(&want, &changing, 4096) {
            asker.on_symbols(&symbols);
        }
    }
    assert!(asker.stats().restarts >= 1);
    assert_eq!(found_set(&asker), true_difference(&changing.after, &eb));
}

// covers: REQ-SYNC-003
#[test]
fn a_lossy_line_with_cuts_changes_the_cost_but_not_the_answer() {
    for seed in 0..12_u64 {
        let (ea, eb) = engines(100 + seed, overlap(20_000, 40 * seed, 25 * seed));
        let faults = Faults::of_seed(seed);
        let (asker, report) = compare_over(&ea, &eb, (faults, seed), CompareConfig::default());
        assert_eq!(found_set(&asker), true_difference(&ea, &eb), "seed {seed}");
        assert!(report.stats.cells_taken <= 65 * seed * 2 + 8, "seed {seed}");
    }
}

// covers: REQ-SYNC-002
#[test]
fn an_element_with_any_state_round_trips_through_a_cell() {
    let key = SessionKey::new(5);
    for presence in [Presence::Held, Presence::Lacking, Presence::Retired] {
        let entry = CompareEntry {
            object: ObjectId([3; 32]),
            state: CompareState {
                manifest: [9; 7],
                presence,
            },
        };
        let bytes = to_bytes(&entry);
        let mut cell = Cell::EMPTY;
        cell.toggle(&bytes, key.digests(&bytes).check, true);
        assert_eq!(cell.pure(&key), Some((entry, Side::There)));
    }
}

// Deliberate breaks (run once on the build box against a throwaway copy; see
// docs/deliberate-breaks.md):
// - `cell.rs`: a cell is pure on its count alone, the check is not compared. Caught by
//   `every_difference_from_none_to_thousands_is_found_exactly` and the lossy-line test.
// - `compare.rs`: every want is `block_max` cells, whatever the difference. Caught by
//   `the_cells_on_the_line_follow_the_difference_not_the_archive`.
// - `compare.rs`: the budget of a part is unlimited, so it never splits. Caught by
//   `a_difference_larger_than_the_budget_splits_and_never_holds_more_than_the_budget`.
// - `compare.rs`: a changed snapshot is ignored. Caught by
//   `a_set_that_changes_during_the_comparison_starts_it_again_and_never_mixes`.
