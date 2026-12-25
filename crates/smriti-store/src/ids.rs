//! The place's own id and the monotonic clock a place measures holds with. Kept plain, so the
//! core's types can replace them later.

use std::fmt;
use std::time::{Duration, Instant};

/// A place, known by the UUID written on it, never by its path. The bytes come from the caller,
/// so this crate needs no source of randomness.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaceId(pub [u8; 16]);

/// The bytes of a SHA-256 digest.
pub type Sha256Bytes = [u8; 32];

/// A moment on one place's own monotonic clock, in nanoseconds since that clock's origin.
/// Moments of two clocks cannot be compared; only durations travel between places.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mono(pub u64);

/// A monotonic clock: it never goes back. Injected, so tests drive time by hand.
pub trait MonotonicClock: Send + Sync {
    /// The present moment.
    fn now(&self) -> Mono;
}

/// The system's monotonic clock (`Instant`), counted from when this value was made.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock {
    origin: Instant,
}

impl SystemClock {
    /// A clock whose origin is now.
    pub fn new() -> SystemClock {
        SystemClock {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock::new()
    }
}

impl MonotonicClock for SystemClock {
    fn now(&self) -> Mono {
        Mono(u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX))
    }
}

impl Mono {
    /// This moment plus `duration`, saturating at the end of time.
    pub fn plus(self, duration: Duration) -> Mono {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        Mono(self.0.saturating_add(nanos))
    }

    /// The time from `earlier` to this moment, zero if `earlier` is later.
    pub fn since(self, earlier: Mono) -> Duration {
        Duration::from_nanos(self.0.saturating_sub(earlier.0))
    }
}

impl fmt::Display for PlaceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for PlaceId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "place:{self}")
    }
}

impl PlaceId {
    /// Reads 32 hexadecimal digits, as [`fmt::Display`] writes them.
    pub fn from_hex(text: &str) -> Option<PlaceId> {
        let mut bytes = [0_u8; 16];
        let digits = text.as_bytes();
        if digits.len() != 32 {
            return None;
        }
        for (slot, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
            let pair_text = std::str::from_utf8(pair).ok()?;
            *slot = u8::from_str_radix(pair_text, 16).ok()?;
        }
        Some(PlaceId(bytes))
    }
}

/// Writes `bytes` as lowercase hexadecimal.
pub fn to_hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        text.push_str(&format!("{byte:02x}"));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_id_round_trips_through_hex() {
        let id = PlaceId([7; 16]);
        assert_eq!(PlaceId::from_hex(&id.to_string()), Some(id));
        assert_eq!(PlaceId::from_hex("zz"), None);
    }

    #[test]
    fn moments_saturate() {
        assert_eq!(Mono(u64::MAX).plus(Duration::from_secs(1)), Mono(u64::MAX));
        assert_eq!(Mono(1).since(Mono(5)), Duration::ZERO);
    }
}
