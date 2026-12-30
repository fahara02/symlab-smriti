//! # smriti-lab
//!
//! The engine room of the Smriti lab page. The real `smriti-core` archive runs here, compiled
//! to WebAssembly, against four simulated places a visitor can break. The places and the index
//! are the simulator's own (`crates/smriti-core/tests/support`), included as they are; the
//! world that carries out wishes follows the simulator's edge. Nothing here decides what the
//! archive does: it only carries out the archive's wishes and the visitor's faults.

mod edge;
mod fate;
mod json;
mod notes;
mod report;
mod world;

#[allow(
    dead_code,
    unused_results,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::all
)]
pub(crate) mod support;

pub use fate::Verdict;
pub use report::Belief;
pub use world::{KEEPSAKES, World, YEAR_MS};

use smriti_core::DomainLevel;
use wasm_bindgen::prelude::wasm_bindgen;

/// The lab, as JavaScript sees it. Times are milliseconds of the lab's own calendar.
#[wasm_bindgen]
pub struct Lab {
    world: World,
    /// The last note the page has seen.
    seen: u64,
}

#[wasm_bindgen]
impl Lab {
    /// Opens the archive over four empty places.
    #[wasm_bindgen(constructor)]
    pub fn new(seed: u32) -> Lab {
        Lab {
            world: World::new(u64::from(seed)),
            seen: 0,
        }
    }

    /// Lets `ms` milliseconds of the calendar pass, the archive working all the while.
    pub fn advance(&mut self, ms: f64) {
        let ms = if ms.is_finite() && ms > 0.0 {
            ms.min(1e12) as u64
        } else {
            0
        };
        let end = self.world.now.saturating_add(ms);
        self.world.run_until(end);
    }

    /// Everything the page draws, as JSON, with the notes it has not seen yet.
    pub fn report(&mut self) -> String {
        let text = self.world.report(self.seen);
        self.seen = self.world.note_seq;
        text
    }

    /// Offers keepsake `n` (1 to 6) to the archive.
    pub fn offer(&mut self, n: u32) {
        self.world.offer(u64::from(n));
    }

    /// Deals a fate. `what` names it, `n` is a keepsake (or 0) and `place` a place (0 to 3).
    /// Answers "ok" or the reason the world refused.
    pub fn fate(&mut self, what: &str, n: u32, place: u32) -> String {
        let (n, place) = (u64::from(n), place as usize);
        let world = &mut self.world;
        let verdict = match what {
            "kill" => world.kill_disk(place),
            "flood" => world.flood(place),
            "delete" => world.delete_by_hand(n, place),
            "flip" => world.flip_bit(n, place),
            "sector" => world.bad_sector(n, place),
            "power" => world.power_cut(place),
            "lie" => world.set_lying(place, true),
            "truth" => world.set_lying(place, false),
            "unplug" => world.set_plugged(place, false),
            "plug" => world.set_plugged(place, true),
            "restore" => world.restore_image(place),
            "crash" => world.crash_engine(),
            "remove" => world.approve_removal(n, place),
            "check" => world.check_now(place),
            "fit" => world.fit_new(place),
            "count-folders" => world.count_by(DomainLevel::Volume),
            "count-disks" => world.count_by(DomainLevel::Device),
            "count-houses" => world.count_by(DomainLevel::Site),
            _ => Err("unknown"),
        };
        verdict.err().unwrap_or("ok").to_owned()
    }
}
