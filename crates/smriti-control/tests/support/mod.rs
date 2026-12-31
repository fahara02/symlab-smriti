//! Shared pieces of the controller tests: a manual clock, a driver loop and scripted probes.
#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::let_underscore_must_use,
    missing_docs,
    unused_results
)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

use smriti_control::*;
use smriti_core::{PlaceId, TimeMs};

pub const SECOND: u64 = 1_000;
pub const MINUTE: u64 = 60_000;
pub const HOUR: u64 = 3_600_000;
pub const DAY: u64 = 86_400_000;

/// A place id from a number.
pub fn place(n: u8) -> PlaceId {
    PlaceId([n; 16])
}

/// A small config with no cap, no window.
pub fn small_config() -> ControlConfig {
    {
        let mut value = ControlConfig::default();
        value.queue_slots = 64;
        value.jobs_max = 16;
        value.ticket_bytes_max = 1_000_000;
        value.checkpoint_items = 1;
        value
    }
}

/// A ticket.
pub fn ticket(job: JobId, item: u64, bytes: u64) -> Ticket {
    Ticket {
        job,
        item,
        bytes,
        place: None,
    }
}

/// One start, as the driver saw it.
#[derive(Clone, Copy, Debug)]
pub struct Started {
    pub at: TimeMs,
    pub ticket: Ticket,
    pub class: Class,
}

/// Runs the controller on a manual clock: every ticket that starts finishes after `work` ms;
/// a wait moves the clock to its end. Stops when idle, when a wait has no end, or at `until`.
pub fn drive(control: &mut Control, now: &mut TimeMs, work: u64, until: TimeMs) -> Vec<Started> {
    let mut started = Vec::new();
    while *now < until {
        match control.next(*now) {
            Next::Run(ticket) => {
                let class = control.job(ticket.job).unwrap().class;
                started.push(Started {
                    at: *now,
                    ticket,
                    class,
                });
                now.0 += work;
                control.finished(*now, ticket, Outcome::Done).unwrap();
            }
            Next::Wait { until: Some(at) } => {
                assert!(at > *now, "a wait must end later: {at:?} at {now:?}");
                *now = at.min(until);
            }
            Next::Wait { until: None } | Next::Idle => break,
        }
    }
    started
}

/// A probe whose answer the test sets.
#[derive(Clone)]
pub struct Scripted {
    pub health: Rc<Cell<Health>>,
    pub asked: Rc<Cell<u64>>,
}

impl Scripted {
    pub fn new() -> Scripted {
        Scripted {
            health: Rc::new(Cell::new(Health::Sound)),
            asked: Rc::new(Cell::new(0)),
        }
    }
}

impl HealthProbe for Scripted {
    fn probe(&mut self, _now: TimeMs) -> Health {
        self.asked.set(self.asked.get() + 1);
        self.health.get()
    }
}

/// A fresh, empty folder for a test.
pub fn scratch(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("smriti-control-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

/// A deterministic stream of numbers.
pub struct Lcg(pub u64);

impl Lcg {
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

/// Counts starts by class.
pub fn by_class(started: &[Started]) -> BTreeMap<Class, usize> {
    let mut counts = BTreeMap::new();
    for start in started {
        *counts.entry(start.class).or_default() += 1;
    }
    counts
}
