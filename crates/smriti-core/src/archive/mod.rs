//! The archive: one command in, one step out. Opening and merging, places, the journal, the
//! intake from queues into the window, the work on each object (the safe write, checks, repair,
//! removal with proof), deadlines and the checks after every step.

pub mod answers;
pub mod checking;
pub mod commands;
pub mod comparing;
pub mod deadlines;
pub mod governing;
pub mod intake;
pub mod invariants;
pub mod journaling;
pub mod machine;
pub mod opening;
pub mod planner;
pub mod presence;
pub mod removal;
pub mod requests;
pub mod state;
pub mod stepper;
pub mod writing;
