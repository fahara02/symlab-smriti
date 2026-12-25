//! Wall-clock time for the few things that need it: the date a request is signed with, and the
//! date an object store keeps a retention until. Injected, so tests sign with a fixed moment.
//! Holds themselves are never measured on this clock.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds in a day.
const DAY_SECONDS: u64 = 86_400;
/// Days from 0000-03-01 to 1970-01-01 in the proleptic Gregorian calendar.
const EPOCH_SHIFT_DAYS: u64 = 719_468;
/// Days in a 400-year era.
const ERA_DAYS: u64 = 146_097;

/// A wall clock: seconds since 1970-01-01T00:00:00Z.
pub trait WallClock: Send + Sync {
    /// The present moment.
    fn unix_seconds(&self) -> u64;
}

/// The system's wall clock.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn unix_seconds(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs())
    }
}

/// A wall clock stopped at one moment, for tests and signing vectors.
#[derive(Clone, Copy, Debug)]
pub struct FixedWallClock(pub u64);

impl WallClock for FixedWallClock {
    fn unix_seconds(&self) -> u64 {
        self.0
    }
}

/// A moment split into its calendar parts (UTC).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Civil {
    /// Year.
    pub year: u64,
    /// Month, 1 to 12.
    pub month: u64,
    /// Day of the month, 1 to 31.
    pub day: u64,
    /// Seconds since midnight.
    pub second_of_day: u64,
}

/// The calendar parts of `seconds` since 1970 (H. Hinnant's `civil_from_days`).
pub fn civil(seconds: u64) -> Civil {
    let days = seconds.checked_div(DAY_SECONDS).unwrap_or(0);
    let second_of_day = seconds.checked_rem(DAY_SECONDS).unwrap_or(0);
    let shifted = days.saturating_add(EPOCH_SHIFT_DAYS);
    let era = div(shifted, ERA_DAYS);
    let day_of_era = shifted.saturating_sub(era.saturating_mul(ERA_DAYS));
    let year_of_era = div(
        day_of_era
            .saturating_sub(div(day_of_era, 1_460))
            .saturating_add(div(day_of_era, 36_524))
            .saturating_sub(div(day_of_era, 146_096)),
        365,
    );
    let day_of_year = day_of_era.saturating_sub(year_days(year_of_era));
    let (month, day) = month_and_day(day_of_year);
    let year = year_of_era
        .saturating_add(era.saturating_mul(400))
        .saturating_add(u64::from(month <= 2));
    Civil {
        year,
        month,
        day,
        second_of_day,
    }
}

/// Division that gives zero for a zero divisor (never used with one).
fn div(number: u64, divisor: u64) -> u64 {
    number.checked_div(divisor).unwrap_or(0)
}

/// Days before year `year_of_era` of an era that starts in March.
fn year_days(year_of_era: u64) -> u64 {
    year_of_era
        .saturating_mul(365)
        .saturating_add(div(year_of_era, 4))
        .saturating_sub(div(year_of_era, 100))
}

/// Month (1 to 12) and day of a day of a year that starts in March.
fn month_and_day(day_of_year: u64) -> (u64, u64) {
    let from_march = div(day_of_year.saturating_mul(5).saturating_add(2), 153);
    let day = day_of_year
        .saturating_sub(div(from_march.saturating_mul(153).saturating_add(2), 5))
        .saturating_add(1);
    let month = if from_march < 10 {
        from_march.saturating_add(3)
    } else {
        from_march.saturating_sub(9)
    };
    (month, day)
}

/// Seconds since 1970 of a calendar moment (H. Hinnant's `days_from_civil`); `None` before
/// 1970 or past 9999.
pub fn unix_seconds_of(moment: Civil) -> Option<u64> {
    if !(1970..=9999).contains(&moment.year) {
        return None;
    }
    let year = moment.year.saturating_sub(u64::from(moment.month <= 2));
    let era = div(year, 400);
    let year_of_era = year.saturating_sub(era.saturating_mul(400));
    let from_march = if moment.month > 2 {
        moment.month.saturating_sub(3)
    } else {
        moment.month.saturating_add(9)
    };
    let day_of_year = div(from_march.saturating_mul(153).saturating_add(2), 5)
        .saturating_add(moment.day)
        .saturating_sub(1);
    let day_of_era = year_days(year_of_era).saturating_add(day_of_year);
    let days = era
        .saturating_mul(ERA_DAYS)
        .saturating_add(day_of_era)
        .saturating_sub(EPOCH_SHIFT_DAYS);
    Some(
        days.saturating_mul(DAY_SECONDS)
            .saturating_add(moment.second_of_day),
    )
}

/// `YYYYMMDD'T'HHMMSS'Z'`, the form a signed request carries.
pub fn amz_date(seconds: u64) -> String {
    let parts = civil(seconds);
    let (hour, minute, second) = clock_parts(parts.second_of_day);
    format!(
        "{:04}{:02}{:02}T{hour:02}{minute:02}{second:02}Z",
        parts.year, parts.month, parts.day
    )
}

/// `YYYY-MM-DD'T'HH:MM:SS'Z'`, the form an object store's retention date takes.
pub fn iso_date(seconds: u64) -> String {
    let parts = civil(seconds);
    let (hour, minute, second) = clock_parts(parts.second_of_day);
    format!(
        "{:04}-{:02}-{:02}T{hour:02}:{minute:02}:{second:02}Z",
        parts.year, parts.month, parts.day
    )
}

/// Reads `YYYY-MM-DDTHH:MM:SS[.fraction]Z`, dropping the fraction.
pub fn parse_iso_date(text: &str) -> Option<u64> {
    let (date, time) = text.trim().split_once('T')?;
    let [year, month, day] = three_numbers(date, '-')?;
    let whole = time.strip_suffix('Z')?.split('.').next()?;
    let [hour, minute, second] = three_numbers(whole, ':')?;
    let fine = (1..=12).contains(&month) && (1..=31).contains(&day);
    let fine = fine && hour < 24 && minute < 60 && second < 60;
    if !fine {
        return None;
    }
    let second_of_day = hour
        .saturating_mul(3_600)
        .saturating_add(minute.saturating_mul(60))
        .saturating_add(second);
    unix_seconds_of(Civil {
        year,
        month,
        day,
        second_of_day,
    })
}

/// Exactly three numbers separated by `separator`.
fn three_numbers(text: &str, separator: char) -> Option<[u64; 3]> {
    let numbers: Vec<u64> = text
        .split(separator)
        .map(str::parse::<u64>)
        .collect::<Result<Vec<u64>, _>>()
        .ok()?;
    <[u64; 3]>::try_from(numbers).ok()
}

fn clock_parts(second_of_day: u64) -> (u64, u64, u64) {
    let hour = second_of_day.checked_div(3_600).unwrap_or(0);
    let minute = second_of_day
        .checked_rem(3_600)
        .and_then(|rest| rest.checked_div(60))
        .unwrap_or(0);
    let second = second_of_day.checked_rem(60).unwrap_or(0);
    (hour, minute, second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        assert_eq!(iso_date(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_date(1_798_243_199), "2026-12-25T23:59:59Z");
    }

    #[test]
    fn dates_round_trip() {
        for seconds in [
            0_u64,
            59,
            951_782_400,
            1_369_353_600,
            1_798_243_199,
            4_102_444_800,
        ] {
            assert_eq!(parse_iso_date(&iso_date(seconds)), Some(seconds));
        }
        assert_eq!(
            parse_iso_date("2026-12-25T10:00:00.123Z"),
            Some(1_798_192_800)
        );
        assert_eq!(parse_iso_date("2026-13-25T10:00:00Z"), None);
        assert_eq!(parse_iso_date("nonsense"), None);
    }
}
