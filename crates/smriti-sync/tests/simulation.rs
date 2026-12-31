//! The seeded simulation of a slow line with cuts: two engines with overlapping archives sync
//! both ways over a line that drops, repeats, delays, reorders, damages, forges and cuts.
//! After every run: both engines converge (the only differences left are manifests that differ,
//! which are for a person), no byte was written unverified, the asker's memory stayed within
//! its budget, and the bytes sent stayed close to the difference. `SMRITI_SEEDS` sets how many
//! seeds (default 24), `SMRITI_SEED` runs one alone. The million-object run is
//! `a_million_objects_compare_in_bounded_memory`.
#![allow(unsafe_code)]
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
    clippy::float_arithmetic,
    missing_docs,
    unused_results,
    clippy::let_underscore_must_use,
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use smriti_core::ObjectId;
use smriti_sync::*;
use support::*;

/// Counts the bytes allocated now and at most, for the memory bound.
struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(now, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The heap above what is allocated now, at most, while `work` runs.
fn peak_during<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let base = NOW.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let out = work();
    (out, PEAK.load(Ordering::Relaxed).saturating_sub(base))
}

fn seeds() -> Vec<u64> {
    if let Ok(one) = std::env::var("SMRITI_SEED") {
        return vec![one.parse().unwrap()];
    }
    let count = std::env::var("SMRITI_SEEDS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(24);
    (0..count).collect()
}

fn overlap_of(seed: u64) -> Overlap {
    let mut rng = Rng(seed ^ 0x51);
    let scale = [0, 1, 10, 100, 1_000, 3_000][(seed % 6) as usize];
    Overlap {
        common: 5_000 + rng.below(50_000),
        only_a: rng.below(scale + 1),
        only_b: rng.below(scale + 1),
        lacking_b: rng.below(scale / 10 + 1),
        conflicts: rng.below(scale / 20 + 1),
        size_max: 2_000 + rng.below(6_000) as u32,
        common_size: 16,
    }
}

struct Outcome {
    d: u64,
    cells: u64,
    compare_bytes: u64,
    compare_peak: usize,
    needed: u64,
    sent: u64,
    line: u64,
    asked_again: u64,
    trace: [u8; 32],
}

/// One seed: B compares with A and pulls what it lacks, then A with B; then they must agree.
fn run(seed: u64) -> Outcome {
    let overlap = overlap_of(seed);
    let (mut a, mut b) = engines(seed + 1_000, overlap);
    a.flaky_ppm = 2_000;
    b.flaky_ppm = 2_000;
    let faults = Faults::of_seed(seed);
    let config = {
        let mut value = CompareConfig::default();
        value.cells_max = 4_096;
        value
    };
    let transfer = {
        let mut value = TransferConfig::default();
        value.piece_min = 1024;
        value.window = 4;
        value.resend_after_ms = 1_500;
        value
    };
    let d = true_difference(&a, &b).len() as u64;

    let ((asker, report), compare_peak) =
        peak_during(|| compare_over(&a, &b, (faults, seed), config));
    assert_eq!(asker.end(), Some(CompareEnd::Decoded), "seed {seed}");
    let found: std::collections::BTreeSet<Found> = asker.found().iter().copied().collect();
    assert_eq!(
        found,
        true_difference(&a, &b),
        "seed {seed}: the difference"
    );
    assert!(
        report.stats.peak_cells <= u64::from(config.cells_max),
        "seed {seed}"
    );
    let difference = classify(asker.found());
    let pull: Vec<ObjectId> = difference
        .missing_here
        .iter()
        .chain(&difference.lacking_here)
        .copied()
        .collect();
    let into_b = pull_over(&a, &mut b, &pull, (faults, seed ^ 1), (transfer, 8, 6));
    b.refresh();

    let (asker_a, report_a) = compare_over(&b, &a, (faults, seed ^ 2), config);
    let back = classify(asker_a.found());
    let into_a = pull_over(
        &b,
        &mut a,
        &back.missing_here,
        (faults, seed ^ 3),
        (transfer, 8, 6),
    );
    a.refresh();

    for report in [&into_b, &into_a] {
        assert_eq!(report.unverified_bytes_written, 0, "seed {seed}");
        // Sent bytes: what was needed, plus pieces asked again after a loss or a bad proof.
        let extra = report.piece_bytes_sent.saturating_sub(report.needed_bytes);
        assert!(
            extra <= (report.asked_again + report.pieces_refused) * 1024 + report.rejected * 16_000,
            "seed {seed}: {extra} bytes sent beyond the need: {report:?}"
        );
    }
    let left = true_difference(&a, &b);
    let conflicts = classify(&left.iter().copied().collect::<Vec<_>>());
    assert_eq!(
        conflicts.missing_here.len() + conflicts.missing_there.len(),
        0,
        "seed {seed}: converged"
    );
    assert_eq!(
        conflicts.lacking_here.len() + conflicts.lacking_there.len(),
        0,
        "seed {seed}"
    );
    assert_eq!(
        left.len() as u64,
        2 * overlap.conflicts,
        "seed {seed}: only manifests differ"
    );
    Outcome {
        d,
        cells: report.stats.cells_taken + report_a.stats.cells_taken,
        compare_bytes: report.bytes_ab + report.bytes_ba,
        compare_peak,
        needed: into_b.needed_bytes + into_a.needed_bytes,
        sent: into_b.piece_bytes_sent + into_a.piece_bytes_sent,
        line: into_b.bytes_on_line + into_a.bytes_on_line,
        asked_again: into_b.asked_again + into_a.asked_again,
        trace: {
            let mut all = blake3::Hasher::new();
            for part in [report.trace, into_b.trace, report_a.trace, into_a.trace] {
                all.update(&part);
            }
            all.update(&a.snapshot());
            all.update(&b.snapshot());
            *all.finalize().as_bytes()
        },
    }
}

// covers: REQ-SYNC-012
#[test]
fn two_engines_converge_over_a_slow_line_with_cuts() {
    let mut worst_cells = 0.0_f64;
    let mut totals = (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
    let mut peak = 0;
    for seed in seeds() {
        let o = run(seed);
        if o.d > 50 {
            worst_cells = worst_cells.max(o.cells as f64 / o.d as f64);
        }
        totals.0 += o.d;
        totals.1 += o.compare_bytes;
        totals.2 += o.needed;
        totals.3 += o.sent;
        totals.4 += o.line;
        peak = peak.max(o.compare_peak);
        println!(
            concat!(
                "seed {seed:>3}: d {:>5}, cells {:>5}, compare bytes {:>7}, ",
                "compare heap peak {:>8}, pieces {:>9}/{:>9} needed, line {:>9}, asked again {}"
            ),
            o.d,
            o.cells,
            o.compare_bytes,
            o.compare_peak,
            o.sent,
            o.needed,
            o.line,
            o.asked_again,
            seed = seed
        );
    }
    println!(
        concat!(
            "SIM_SYNC_LINE: differences {}, compare bytes {} ({:.1} per difference), ",
            "piece bytes {} sent for {} needed ({:.3}), line bytes {}, ",
            "worst cells per difference {:.2}, compare heap peak {} bytes"
        ),
        totals.0,
        totals.1,
        totals.1 as f64 / totals.0.max(1) as f64,
        totals.3,
        totals.2,
        totals.3 as f64 / totals.2.max(1) as f64,
        totals.4,
        worst_cells,
        peak
    );
}

// covers: REQ-SYNC-004, REQ-SYNC-005
#[test]
fn a_million_objects_compare_in_bounded_memory() {
    for d in [10_u64, 1_000, 5_000] {
        let overlap = Overlap {
            common: 1_000_000 - d,
            only_a: d / 2,
            only_b: d - d / 2,
            common_size: 16,
            size_max: 64,
            ..Overlap::default()
        };
        let (a, b) = engines(77 + d, overlap);
        let faults = Faults {
            drop_ppm: 20_000,
            repeat_ppm: 20_000,
            cut_every_ms: 5_000,
            cut_ms: 500,
            bytes_per_ms: 1_000,
            ..Faults::of_seed(d)
        };
        let config = CompareConfig::default();
        let start = std::time::Instant::now();
        let ((asker, report), heap) = peak_during(|| compare_over(&a, &b, (faults, d), config));
        assert_eq!(asker.end(), Some(CompareEnd::Decoded));
        assert_eq!(asker.found().len() as u64, d);
        assert!(heap < 16 * 1024 * 1024, "heap {heap}");
        assert!(report.stats.cells_taken <= 2 * d + 8);
        println!(
            concat!(
                "MILLION: N 1000000 d {d}: cells to decode {} ({:.2}/d), cells sent {}, ",
                "line bytes {} ({:.0}/d), heap peak {} bytes, passes {}, {:.1} s"
            ),
            report.stats.cells_taken,
            report.stats.cells_taken as f64 / d as f64,
            report.teller.cells_sent,
            report.bytes_ab + report.bytes_ba,
            (report.bytes_ab + report.bytes_ba) as f64 / d as f64,
            heap,
            report.teller.passes,
            start.elapsed().as_secs_f64(),
            d = d
        );
    }
}

// covers: REQ-SYNC-016
#[test]
fn the_same_seed_gives_the_same_bytes() {
    for seed in [3_u64, 4, 9] {
        let first = run(seed);
        let second = run(seed);
        assert_eq!(
            first.trace, second.trace,
            "seed {seed}: every frame, every result"
        );
        println!("seed {seed}: trace {:02x?}", &first.trace[..8]);
    }
}
