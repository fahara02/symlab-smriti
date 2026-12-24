//! Guarantee 15, Idempotent: an answer sent twice counts once; an object offered twice is
//! written once; a known object offered again is not written again.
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

// covers: REQ-IDEM-001
#[test]
fn answers_and_offers_sent_twice_count_once() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    let again = bench.step(Command::Accept(incoming(1)));
    assert_eq!(again.answer, Answer::AlreadyHad);
    let wish = bench
        .pending
        .iter()
        .find(|wish| matches!(wish.kind, WishKind::Fetch { .. }))
        .cloned()
        .unwrap();
    bench.answer(&wish, WishAnswer::Fetched(None));
    let twice = bench.step(Command::Answer {
        wish: wish.id,
        answer: WishAnswer::Fetched(None),
    });
    assert_eq!(twice.answer, Answer::Refused(Refused::UnknownWish));
    assert!(
        twice.events.is_empty() && twice.wishes.is_empty(),
        "the second answer changes nothing"
    );
    bench.settle(500);
    let writes = |bench: &Bench| {
        bench
            .events
            .iter()
            .filter(|event| matches!(event, EventKind::Receipt { first: true, .. }))
            .count()
    };
    assert_eq!(writes(&bench), 1);
    let offered = bench.step(Command::Accept(incoming(1)));
    assert_eq!(offered.answer, Answer::Taken);
    bench.settle(50);
    assert!(bench.has_event(|event| matches!(event, EventKind::AlreadyAccepted { .. })));
    assert_eq!(writes(&bench), 1, "a known object is not written again");
    assert!(
        !bench
            .pending
            .iter()
            .any(|wish| matches!(wish.kind, WishKind::WriteTemp { .. }))
    );
}

// Deliberate break: in crates/smriti-core/src/archive/answers.rs, an answered wish stays in
// flight: "let _answered = st.state.flights.remove(&wish);" is removed.
// Result recorded in docs/deliberate-breaks.md.
