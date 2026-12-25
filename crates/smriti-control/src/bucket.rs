//! The bandwidth cap: a token bucket on the engine's own clock. Credit grows by the rate with
//! the moments given, up to the burst. A ticket starts when the credit covers it, or covers a
//! full bucket for a ticket larger than the burst; its bytes are then taken, and the credit may
//! go below zero, so over any stretch of time `T` no more than `burst + rate × T` bytes start.
//! Pure integer arithmetic in thousandths of a byte: the same moments give the same answers.

use smriti_core::TimeMs;

/// Milliseconds in a second: credit is kept in bytes × this.
const MS_PER_SECOND: i128 = 1_000;

/// A bandwidth cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cap {
    /// Bytes a second, at least 1.
    pub bytes_per_second: u64,
    /// The most bytes that may start at once after a quiet time, at least 1.
    pub burst_bytes: u64,
}

/// A token bucket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bucket {
    cap: Cap,
    credit: i128,
    last: TimeMs,
}

impl Bucket {
    /// A full bucket at `now`.
    #[must_use]
    pub fn new(cap: Cap, now: TimeMs) -> Bucket {
        Bucket {
            cap,
            credit: Bucket::scaled(cap.burst_bytes),
            last: now,
        }
    }

    /// The cap.
    #[must_use]
    pub fn cap(&self) -> Cap {
        self.cap
    }

    /// Bytes in thousandths.
    fn scaled(bytes: u64) -> i128 {
        i128::from(bytes).saturating_mul(MS_PER_SECOND)
    }

    /// Brings the credit up to `now`. A moment earlier than the last adds nothing.
    pub fn refill(&mut self, now: TimeMs) {
        let elapsed = i128::from(now.since(self.last).0);
        let grown = i128::from(self.cap.bytes_per_second).saturating_mul(elapsed);
        let full = Bucket::scaled(self.cap.burst_bytes);
        self.credit = self.credit.saturating_add(grown).min(full);
        self.last = self.last.max(now);
    }

    /// The credit a ticket of `bytes` needs before it may start.
    fn needed(&self, bytes: u64) -> i128 {
        Bucket::scaled(bytes.min(self.cap.burst_bytes))
    }

    /// The moment a ticket of `bytes` may start: `now` or later. Call after [`Bucket::refill`].
    #[must_use]
    pub fn ready_at(&self, bytes: u64, now: TimeMs) -> TimeMs {
        let short = self.needed(bytes).saturating_sub(self.credit);
        if short <= 0 {
            return now;
        }
        let rate = i128::from(self.cap.bytes_per_second.max(1));
        let wait = short
            .saturating_add(rate.saturating_sub(1))
            .checked_div(rate)
            .unwrap_or(0);
        TimeMs(
            now.0
                .saturating_add(u64::try_from(wait).unwrap_or(u64::MAX)),
        )
    }

    /// Takes the bytes of a ticket that starts.
    pub fn take(&mut self, bytes: u64) {
        self.credit = self.credit.saturating_sub(Bucket::scaled(bytes));
    }

    /// The most a turn can wait for this bucket: a ticket of `ticket_max` bytes after the
    /// credit was driven lowest by another such ticket, in milliseconds, rounded up.
    #[must_use]
    pub fn turn_wait_bound_ms(&self, ticket_max: u64) -> u64 {
        let lowest =
            Bucket::scaled(ticket_max.saturating_sub(self.cap.burst_bytes.min(ticket_max)));
        let short = lowest.saturating_add(self.needed(ticket_max));
        let rate = i128::from(self.cap.bytes_per_second.max(1));
        let wait = short
            .saturating_add(rate.saturating_sub(1))
            .checked_div(rate)
            .unwrap_or(0);
        u64::try_from(wait).unwrap_or(u64::MAX)
    }
}

#[cfg(test)]
mod tests {
    use super::{Bucket, Cap};
    use smriti_core::TimeMs;

    // covers: REQ-CONTROL-006
    #[test]
    fn the_bucket_refills_at_its_rate_and_lets_large_tickets_through_from_full() {
        let cap = Cap {
            bytes_per_second: 1_000,
            burst_bytes: 500,
        };
        let mut bucket = Bucket::new(cap, TimeMs(0));
        assert_eq!(bucket.ready_at(400, TimeMs(0)), TimeMs(0));
        bucket.take(400);
        assert_eq!(bucket.ready_at(400, TimeMs(0)), TimeMs(300));
        bucket.refill(TimeMs(10_000));
        assert_eq!(bucket.ready_at(2_000, TimeMs(10_000)), TimeMs(10_000));
        bucket.take(2_000);
        assert_eq!(bucket.ready_at(1, TimeMs(10_000)), TimeMs(11_501));
        assert_eq!(bucket.turn_wait_bound_ms(2_000), 2_000);
    }
}
