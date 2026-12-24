//! Guarantee 14, Atomic: a step that meets a broken rule of the core's own gives out nothing,
//! and every later command answers with the fault; opened again from its files, the archive is
//! at the state before.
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

// covers: REQ-ATOM-001
#[test]
fn a_fault_gives_out_nothing_and_the_files_give_back_the_state_before() {
    let mut world = World::new(Config::calm(8, four_places(), 3));
    world.start();
    for n in 1..=3 {
        world.offer(n);
    }
    world.run_until(2 * DAY_MS);
    let before = world.index.bytes();
    let archive = world.archive.as_mut().unwrap();
    archive.arm_fault_for_tests("armed-for-tests");
    let step = archive.step(
        TimeMs(world.now + world.host_offset),
        &Command::Accept(incoming(9)),
    );
    let fault = InternalFault {
        rule: "armed-for-tests",
    };
    assert_eq!(step, Step::new(Answer::Fault(fault)), "nothing given out");
    let later = archive.step(TimeMs(world.now + world.host_offset + 1), &Command::Tick);
    assert_eq!(later, Step::new(Answer::Fault(fault)));
    assert_eq!(archive.fault(), Some(fault));
    world.crash();
    world.run_until(world.now + DAY_MS);
    assert_eq!(
        world.index.bytes(),
        before,
        "the files give back the state before the fault"
    );
    world.check_rebuild();
}

// Deliberate break: in crates/smriti-core/src/archive/machine.rs, `run` gives out the step's
// events with the fault: "Step::new(Answer::Fault(fault))" in the fault arm becomes
// "Step { answer: Answer::Fault(fault), ..st.step }".
// Result recorded in docs/deliberate-breaks.md.
