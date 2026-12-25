//! The host's clock: the moments the archive is given. It starts at the wall clock, so moments
//! of two runs can be compared, and then moves by the monotonic clock, so it never jumps within
//! a run. The core counts a moment earlier than the last as the last.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Where the engine reads the present moment, in milliseconds.
pub trait HostClock {
    /// The present moment.
    fn now_ms(&self) -> u64;
}

/// The wall clock at start, moved on by the monotonic clock.
#[derive(Clone, Copy, Debug)]
pub struct SystemHostClock {
    wall_at_start_ms: u64,
    start: Instant,
}

impl SystemHostClock {
    /// A clock that starts at the wall clock's present moment.
    pub fn new() -> SystemHostClock {
        let wall_at_start_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| {
                u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
            });
        SystemHostClock {
            wall_at_start_ms,
            start: Instant::now(),
        }
    }
}

impl Default for SystemHostClock {
    fn default() -> Self {
        SystemHostClock::new()
    }
}

impl HostClock for SystemHostClock {
    fn now_ms(&self) -> u64 {
        let elapsed = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.wall_at_start_ms.saturating_add(elapsed)
    }
}

/// A clock moved by hand, for tests: copies share one moment.
#[derive(Clone, Debug, Default)]
pub struct ManualHostClock {
    now_ms: Arc<AtomicU64>,
}

impl ManualHostClock {
    /// A clock standing at `now_ms`.
    pub fn new(now_ms: u64) -> ManualHostClock {
        ManualHostClock {
            now_ms: Arc::new(AtomicU64::new(now_ms)),
        }
    }

    /// Moves the clock on by `ms`.
    pub fn advance(&self, ms: u64) {
        let _before = self.now_ms.fetch_add(ms, Ordering::SeqCst);
    }
}

impl HostClock for ManualHostClock {
    fn now_ms(&self) -> u64 {
        self.now_ms.load(Ordering::SeqCst)
    }
}
