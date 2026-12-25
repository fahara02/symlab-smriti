//! Time windows: stretches of the local day (such as 01:00-05:00) in which a class, or work at
//! a place, may run. Local time is the engine's moment moved by an offset the host states, so
//! the same moments and offset give the same answers; no time-zone table is read.

use smriti_core::{PlaceId, TimeMs};

use crate::class::Class;
use crate::error::ConfigProblem;

/// Milliseconds in a minute.
const MS_PER_MINUTE: u64 = 60_000;
/// Minutes in a day.
pub const MINUTES_PER_DAY: u16 = 1_440;
/// Milliseconds in a day.
const MS_PER_DAY: i128 = 86_400_000;

/// A stretch of the local day, from `start` up to but not including `end`, in minutes after
/// midnight. A window whose end is before its start runs over midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DayWindow {
    /// The first minute.
    pub start: u16,
    /// The minute after the last.
    pub end: u16,
}

impl DayWindow {
    /// A window from `start_hour:start_minute` to `end_hour:end_minute`.
    #[must_use]
    pub fn hours(start: (u16, u16), end: (u16, u16)) -> DayWindow {
        let minute = |(hour, minute): (u16, u16)| hour.saturating_mul(60).saturating_add(minute);
        DayWindow {
            start: minute(start),
            end: minute(end),
        }
    }

    /// Checks the window lies within one day and is not empty.
    ///
    /// # Errors
    /// [`ConfigProblem::BadWindow`].
    pub fn check(&self) -> Result<(), ConfigProblem> {
        let inside = self.start < MINUTES_PER_DAY && self.end < MINUTES_PER_DAY;
        if inside && self.start != self.end {
            Ok(())
        } else {
            Err(ConfigProblem::BadWindow)
        }
    }

    /// True when the local moment `of_day` (milliseconds after midnight) lies inside.
    #[must_use]
    fn contains(&self, of_day: u64) -> bool {
        let start = u64::from(self.start).saturating_mul(MS_PER_MINUTE);
        let end = u64::from(self.end).saturating_mul(MS_PER_MINUTE);
        if start < end {
            start <= of_day && of_day < end
        } else {
            of_day >= start || of_day < end
        }
    }

    /// Milliseconds from the local moment `of_day` to the window's next start.
    #[must_use]
    fn until_start(&self, of_day: u64) -> u64 {
        let start = i128::from(u64::from(self.start).saturating_mul(MS_PER_MINUTE));
        let gap = start
            .saturating_sub(i128::from(of_day))
            .rem_euclid(MS_PER_DAY);
        u64::try_from(gap).unwrap_or(0)
    }
}

/// What a window rule applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Every ticket of a class.
    Class(Class),
    /// Every ticket at a place.
    Place(PlaceId),
}

/// The windows in which a scope may run: open when any of them is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowRule {
    /// What it applies to.
    pub scope: Scope,
    /// Its windows.
    pub windows: Vec<DayWindow>,
}

/// The local day as the host states it: minutes east of the engine clock's zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalOffset {
    /// Minutes to add to the engine's moment for local time; negative for west.
    pub minutes: i32,
}

impl LocalOffset {
    /// Checks the offset is less than a day.
    ///
    /// # Errors
    /// [`ConfigProblem::BadOffset`].
    pub fn check(&self) -> Result<(), ConfigProblem> {
        if self.minutes.unsigned_abs() < u32::from(MINUTES_PER_DAY) {
            Ok(())
        } else {
            Err(ConfigProblem::BadOffset)
        }
    }

    /// Milliseconds after local midnight at `now`.
    #[must_use]
    pub fn of_day(&self, now: TimeMs) -> u64 {
        let shift = i128::from(self.minutes).saturating_mul(i128::from(MS_PER_MINUTE));
        let local = i128::from(now.0)
            .saturating_add(shift)
            .rem_euclid(MS_PER_DAY);
        u64::try_from(local).unwrap_or(0)
    }
}

impl WindowRule {
    /// Checks every window, and that the rule has one.
    ///
    /// # Errors
    /// [`ConfigProblem::BadWindow`].
    pub fn check(&self) -> Result<(), ConfigProblem> {
        if self.windows.is_empty() {
            return Err(ConfigProblem::BadWindow);
        }
        self.windows.iter().try_for_each(DayWindow::check)
    }

    /// When the rule is closed at `now`, the moment it next opens; none when open.
    #[must_use]
    pub fn opens_at(&self, now: TimeMs, offset: LocalOffset) -> Option<TimeMs> {
        let of_day = offset.of_day(now);
        if self.windows.iter().any(|window| window.contains(of_day)) {
            return None;
        }
        let wait = self
            .windows
            .iter()
            .map(|window| window.until_start(of_day))
            .min()
            .unwrap_or(0);
        Some(TimeMs(now.0.saturating_add(wait)))
    }
}

#[cfg(test)]
mod tests {
    use super::{DayWindow, LocalOffset, Scope, WindowRule};
    use crate::class::Class;
    use smriti_core::TimeMs;

    const HOUR: u64 = 3_600_000;

    // covers: REQ-CONTROL-007
    #[test]
    fn a_window_over_midnight_opens_and_closes_in_local_time() {
        let rule = WindowRule {
            scope: Scope::Class(Class::Check),
            windows: vec![DayWindow::hours((23, 0), (2, 0))],
        };
        let offset = LocalOffset { minutes: 120 };
        assert_eq!(rule.opens_at(TimeMs(21 * HOUR), offset), None);
        assert_eq!(rule.opens_at(TimeMs(23 * HOUR + 1), offset), None);
        assert_eq!(rule.opens_at(TimeMs(HOUR), offset), Some(TimeMs(21 * HOUR)));
        assert!(DayWindow::hours((1, 0), (1, 0)).check().is_err());
        assert!(LocalOffset { minutes: -1_500 }.check().is_err());
    }
}
