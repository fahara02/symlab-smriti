//! The seeded simulator: decades of places failing, run in minutes, every guarantee checked
//! after every step. `SMRITI_SEEDS` sets how many seeds (default 100) from `SMRITI_FIRST`
//! (default 0), `SMRITI_SEED` runs one
//! alone, `SMRITI_TRACE=1` prints its commands and steps. A failure names its seed.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(clippy::arithmetic_side_effects, clippy::as_conversions, missing_docs)]
#![allow(clippy::print_stdout, unused_results, clippy::too_many_lines)]
#![allow(clippy::wildcard_enum_match_arm, clippy::let_underscore_must_use)]
#![allow(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

mod support;

use std::collections::BTreeMap;

use support::setup::YEAR_MS;
use support::world::{Config, Outcome, World};

fn seeds() -> Vec<u64> {
    if let Some(seed) = std::env::var("SMRITI_SEED")
        .ok()
        .and_then(|value| value.parse().ok())
    {
        return vec![seed];
    }
    let count = std::env::var("SMRITI_SEEDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(100);
    let first: u64 = std::env::var("SMRITI_FIRST")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    (first..first + count).collect()
}

/// Runs one seed; a failure is reported with its seed and kept, so every seed still runs.
fn run(seed: u64) -> Result<Outcome, u64> {
    let outcome = std::panic::catch_unwind(|| World::new(Config::random(seed)).run());
    outcome.map_err(|_| {
        println!("simulation failed at seed {seed} (SMRITI_SEED={seed} to run it alone)");
        seed
    })
}

// covers: REQ-SIM-001, REQ-SIM-002, REQ-LOSS-001, REQ-DURABLE-001, REQ-COUNT-001, REQ-REMOVE-001
// covers: REQ-FILES-001, REQ-HISTORY-001, REQ-STARVE-002, REQ-STOP-001, REQ-BOUND-002
// covers: REQ-THROW-001, REQ-WORK-001, REQ-IDEM-001, REQ-ORDER-001, REQ-GOV-019, REQ-GOV-020
// covers: REQ-CORR-005, REQ-REMOVE-007, REQ-REMOVE-008, REQ-REMOVE-009
#[test]
fn seeded_worlds_keep_every_guarantee() {
    let seeds = seeds();
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4);
    let chunks: Vec<Vec<u64>> = (0..threads)
        .map(|part| {
            seeds
                .iter()
                .copied()
                .filter(|seed| *seed as usize % threads == part)
                .collect()
        })
        .collect();
    let results: Vec<Result<Outcome, u64>> = std::thread::scope(|scope| {
        let handles: Vec<_> = chunks
            .iter()
            .map(|chunk| {
                scope.spawn(move || chunk.iter().map(|seed| run(*seed)).collect::<Vec<_>>())
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().unwrap())
            .collect()
    });
    let failed: Vec<u64> = results
        .iter()
        .filter_map(|result| result.clone().err())
        .collect();
    assert!(failed.is_empty(), "failing seeds: {failed:?}");
    let outcomes: Vec<Outcome> = results.into_iter().filter_map(Result::ok).collect();
    let steps: u64 = outcomes.iter().map(|outcome| outcome.steps).sum();
    let simulated: u64 = outcomes.iter().map(|outcome| outcome.simulated_ms).sum();
    let accepted: u64 = outcomes.iter().map(|outcome| outcome.accepted).sum();
    let removals: u64 = outcomes.iter().map(|outcome| outcome.removals).sum();
    let rebuilds: u64 = outcomes
        .iter()
        .map(|outcome| outcome.checks_of_rebuild)
        .sum();
    let mut faults: BTreeMap<&str, u64> = BTreeMap::new();
    for outcome in &outcomes {
        for (name, count) in &outcome.faults {
            *faults.entry(name).or_insert(0) += count;
        }
    }
    println!(
        "simulated {} seeds: {} years, {steps} steps, {accepted} objects accepted, \
         {removals} removals, {rebuilds} rebuilds compared",
        outcomes.len(),
        simulated / YEAR_MS
    );
    println!("faults applied: {faults:?}");
    governance_summary(&outcomes);
    if outcomes.len() >= 200 {
        for name in [
            "silent corruption",
            "whole place lost",
            "power cut at a place",
            "engine crash",
            "old disk restored",
            "holder restart",
        ] {
            assert!(
                faults.get(name).copied().unwrap_or(0) > 0,
                "no seed applied {name}"
            );
        }
        assert!(removals > 0, "no seed removed a copy");
    }
}

/// Prints what governance did in the run, and, over 200 seeds or more, that it did something.
fn governance_summary(outcomes: &[Outcome]) {
    let governed: u64 = outcomes
        .iter()
        .map(|outcome| outcome.governance_facts)
        .sum();
    let disposed: u64 = outcomes.iter().map(|outcome| outcome.disposed).sum();
    println!(
        "governance facts taken: {governed}, objects removed at the end of retention: {disposed}"
    );
    if outcomes.len() >= 200 {
        assert!(governed > 0 && disposed > 0, "no seed governed");
    }
}

// covers: REQ-SAME-001
#[test]
fn the_same_seed_gives_the_same_bytes() {
    for seed in seeds().into_iter().take(50) {
        let first = World::new(Config::random(seed)).run();
        let second = World::new(Config::random(seed)).run();
        assert_eq!(first, second, "seed {seed}: two runs differ");
    }
}
