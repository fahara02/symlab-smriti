//! Units. Every quantity the core counts is a type of its own, so a moment cannot be passed
//! where a duration is meant. Arithmetic saturates or is checked; none can overflow.

/// A moment on the host's monotonic clock, in milliseconds. The core never reads a clock: every
/// command brings its moment, and a moment earlier than the last counts as the last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeMs(pub u64);

/// A length of time in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DurationMs(pub u64);

impl TimeMs {
    /// This moment plus a duration; the end of time when it would overflow.
    #[must_use]
    pub const fn after(self, duration: DurationMs) -> TimeMs {
        TimeMs(self.0.saturating_add(duration.0))
    }

    /// This moment less a duration; the start of time when it would go below it.
    #[must_use]
    pub const fn before(self, duration: DurationMs) -> TimeMs {
        TimeMs(self.0.saturating_sub(duration.0))
    }

    /// The time from `earlier` to this moment; zero when `earlier` lies after it.
    #[must_use]
    pub const fn since(self, earlier: TimeMs) -> DurationMs {
        DurationMs(self.0.saturating_sub(earlier.0))
    }

    /// True once this moment has come at `now`.
    #[must_use]
    pub const fn has_come(self, now: TimeMs) -> bool {
        now.0 >= self.0
    }
}

/// The number of an event, from 1, without holes, in one run of an archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seq(pub u64);

/// How many times the archive was opened. The host passes a number larger than any before; it is
/// part of every wish id, so an answer to a wish of an earlier run is never taken for a new one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Epoch(pub u32);

/// The id of a wish: the epoch and a counter inside it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WishId {
    /// The run that made the wish.
    pub epoch: Epoch,
    /// The counter, from 1.
    pub number: u64,
}

/// The number of a journal record: a logical clock. A new record takes one more than the
/// largest number the archive has seen from any writer, so records sort by cause, not by any
/// wall clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordNo(pub u64);

impl RecordNo {
    /// The next number, saturating.
    #[must_use]
    pub const fn next(self) -> RecordNo {
        RecordNo(self.0.saturating_add(1))
    }
}

/// A size in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ByteCount(pub u64);

/// A chance in parts per billion, for the loss-risk display: 1,000,000,000 is certain.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PartsPerBillion(pub u64);

impl PartsPerBillion {
    /// Certainty.
    pub const CERTAIN: PartsPerBillion = PartsPerBillion(1_000_000_000);

    /// The chance, held to at most certainty.
    #[must_use]
    pub const fn capped(self) -> PartsPerBillion {
        if self.0 > Self::CERTAIN.0 {
            Self::CERTAIN
        } else {
            self
        }
    }
}
