//! Guarantee 13, Action faults don't halt: a failing wish is an entry in the step's failures,
//! and the step and the archive go on.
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

// covers: REQ-HALT-001
#[test]
fn every_wish_failing_fills_the_failures_and_the_archive_goes_on() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    for n in 1..=3 {
        bench.step(Command::Accept(incoming(n)));
    }
    let mut failed = 0;
    for _ in 0..300 {
        let Some(wish) = bench.pending.first().cloned() else {
            break;
        };
        if matches!(wish.kind, WishKind::Forget { .. } | WishKind::ReadJournals) {
            bench.pending.remove(0);
            continue;
        }
        let step = bench.answer(&wish, WishAnswer::Failed(WishFailure::Io));
        assert_eq!(step.answer, Answer::Taken);
        assert!(step.failures.contains(&Failure::WishFailed {
            wish: wish.id,
            failure: WishFailure::Io
        }));
        failed += 1;
    }
    assert!(failed > 0);
    assert!(bench.archive.is_running());
    // A journal record every place refused waits its bounded pause (REQ-WORK-004), at most a
    // minute: the clock passes it.
    bench.tick_at(bench.now + 61_000);
    for n in 1..=3 {
        bench.step(Command::Accept(incoming(n)));
    }
    bench.settle(1_000);
    assert_eq!(
        bench.index.objects.len(),
        3,
        "after the faults, the work is done"
    );
}

// Deliberate break: in crates/smriti-core/src/archive/answers.rs, failures are dropped: the
// "st.failure(Failure::WishFailed {" call in `route` is removed.
// Result recorded in docs/deliberate-breaks.md.
