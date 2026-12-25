//! Shared by the guarantee files and the simulator: a seeded random source, a stand-in chain
//! hash, ids and settings, the index (the edge's cache, folded from facts), the simulated
//! places with their faults, the world that runs an archive against them, and the checks every
//! step must pass.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions
)]
#![allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]
#![allow(clippy::wildcard_enum_match_arm, clippy::too_many_arguments)]
#![allow(
    clippy::type_complexity,
    clippy::print_stdout,
    clippy::excessive_nesting
)]

pub mod checks;
pub mod edge;
pub mod faults;
pub mod governing;
pub mod index;
pub mod rng;
pub mod setup;
pub mod store;
pub mod swarm;
pub mod world;
