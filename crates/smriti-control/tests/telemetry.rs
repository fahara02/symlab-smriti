//! Place telemetry on a manual clock: space from a folder and from a place's own probe, growth
//! per day from a bounded ring, the forecast with its window, and the last error per place.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::wildcard_enum_match_arm,
    clippy::as_conversions,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    missing_docs,
    unused_results
)]

mod support;

use std::cell::Cell;

use smriti_control::telemetry::growth::{Forecast, NoForecast};
use smriti_control::telemetry::space::{FolderSpace, Space, SpaceError, SpaceProbe};
use smriti_control::telemetry::{PlaceFault, Telemetry, TelemetryConfig, TelemetryError};
use smriti_core::{DurationMs, TimeMs, WishFailure};
use support::*;

const GB: u64 = 1_000_000_000;

/// A place's own probe whose answer the test sets.
struct Volume {
    answer: Cell<Result<Space, SpaceError>>,
}

impl SpaceProbe for Volume {
    fn space(&self) -> Result<Space, SpaceError> {
        self.answer.get()
    }
}

/// A volume of `total` bytes with `used` used and 1 GB kept back.
fn volume(total: u64, used: u64) -> Result<Space, SpaceError> {
    Ok(Space {
        total,
        free: total - used,
        available: (total - used).saturating_sub(GB),
    })
}

// covers: REQ-TELEMETRY-001
#[test]
fn a_folder_tells_its_space_and_a_missing_one_a_typed_error() {
    let folder = scratch("space");
    let space = FolderSpace::new(&folder).space().unwrap();
    assert!(space.total > 0);
    assert!(space.available <= space.free && space.free <= space.total);
    assert_eq!(space.used(), space.total - space.free);
    let missing = FolderSpace::new(folder.join("not-there")).space();
    assert_eq!(missing, Err(SpaceError::NotFound));
    let mut telemetry = Telemetry::new(TelemetryConfig::default()).unwrap();
    let now = TimeMs(5);
    telemetry
        .sample(now, place(1), &FolderSpace::new(&folder))
        .unwrap();
    let report = telemetry.report(now, place(1)).unwrap();
    assert_eq!(report.space.map(|(at, _)| at), Some(now));
    assert_eq!(
        report.forecast,
        Forecast::Unknown(NoForecast::TooFewSamples)
    );
    assert_eq!(report.last_error, None);
}

// covers: REQ-TELEMETRY-002
#[test]
fn steady_growth_gives_a_full_in_forecast_with_its_window() {
    // The ring holds more than the window, so the window decides which samples count.
    let config = {
        let mut value = TelemetryConfig::default();
        value.samples_max = 2_000;
        value
    };
    let mut telemetry = Telemetry::new(config).unwrap();
    let probe = Volume {
        answer: Cell::new(volume(100 * GB, 10 * GB)),
    };
    let mut now = TimeMs(0);
    // Forty days, a reading every ten minutes: flat for ten days, then 2 GB a day, plus noise
    // within each hour.
    for step in 0..(40 * 144_u64) {
        let wobble = (step % 6) * 1_000_000;
        let grown = step.saturating_sub(10 * 144) * 2 * GB / 144;
        let used = 10 * GB + grown + wobble;
        probe.answer.set(volume(100 * GB, used));
        telemetry.sample(now, place(3), &probe).unwrap();
        now.0 += 10 * MINUTE;
    }
    let report = telemetry.report(now, place(3)).unwrap();
    let growth = report.growth.unwrap();
    assert!((2 * GB - GB / 100..=2 * GB + GB / 100).contains(&(growth.per_day as u64)));
    // The window is the last 30 days; samples are kept one an hour.
    assert_eq!(report.window_from, TimeMs(now.0 - 30 * DAY));
    assert!(growth.from >= report.window_from && growth.to < now);
    assert!((710..=721).contains(&growth.samples), "{growth:?}");
    let (_, space) = report.space.unwrap();
    match report.forecast {
        Forecast::FullIn { days, growth: used } => {
            assert_eq!(used, growth);
            assert_eq!(days, space.available / growth.per_day as u64);
            assert!((14..=15).contains(&days), "{days}");
        }
        other => panic!("{other:?}"),
    }
    // A place that shrinks is not forecast to fill.
    let shrinking = Volume {
        answer: Cell::new(volume(10 * GB, 5 * GB)),
    };
    for day in 0..5 {
        shrinking.answer.set(volume(10 * GB, 5 * GB - day * GB / 2));
        telemetry
            .sample(TimeMs(day * DAY), place(4), &shrinking)
            .unwrap();
    }
    let report = telemetry.report(TimeMs(5 * DAY), place(4)).unwrap();
    assert!(matches!(report.forecast, Forecast::NotGrowing(_)));
}

// covers: REQ-TELEMETRY-003
#[test]
fn the_ring_and_the_place_table_are_bounded() {
    let mut config = TelemetryConfig::default();
    config.places_max = 2;
    config.samples_max = 10;
    config.spacing = DurationMs(HOUR);
    config.window = DurationMs(365 * DAY);
    let mut telemetry = Telemetry::new(config).unwrap();
    for minute in 0..(100 * 60) {
        let reading = volume(100 * GB, GB + minute * 1_000);
        telemetry
            .record(TimeMs(minute * MINUTE), place(1), reading)
            .unwrap();
    }
    let now = TimeMs(100 * HOUR);
    let report = telemetry.report(now, place(1)).unwrap();
    let growth = report.growth.unwrap();
    assert_eq!(growth.samples, 10);
    assert_eq!(growth.from, TimeMs(90 * HOUR));
    assert_eq!(growth.per_day, 1_000 * 1_440);
    assert_eq!(report.space.unwrap().0, TimeMs((100 * 60 - 1) * MINUTE));
    telemetry.record(now, place(2), volume(GB * 2, GB)).unwrap();
    assert_eq!(
        telemetry.record(now, place(3), volume(GB * 2, GB)),
        Err(TelemetryError::TooManyPlaces)
    );
    assert_eq!(telemetry.reports(now).len(), 2);
    let zero = {
        let mut value = config;
        value.samples_max = 0;
        value
    };
    assert_eq!(Telemetry::new(zero), Err(TelemetryError::ZeroSize));
}

// covers: REQ-TELEMETRY-004
#[test]
fn the_last_error_of_a_place_is_typed_and_counted() {
    let mut telemetry = Telemetry::new(TelemetryConfig::default()).unwrap();
    let probe = Volume {
        answer: Cell::new(Err(SpaceError::Away)),
    };
    telemetry.sample(TimeMs(1), place(5), &probe).unwrap();
    telemetry.sample(TimeMs(2), place(5), &probe).unwrap();
    let last = telemetry
        .report(TimeMs(2), place(5))
        .unwrap()
        .last_error
        .unwrap();
    assert_eq!(
        (last.at, last.fault, last.in_a_row),
        (TimeMs(2), PlaceFault::Space(SpaceError::Away), 2)
    );
    assert_eq!(
        telemetry.report(TimeMs(2), place(5)).unwrap().forecast,
        Forecast::Unknown(NoForecast::NoSpace)
    );
    // Numbers that do not fit together are an error, not a reading.
    probe.answer.set(Ok(Space {
        total: 1,
        free: 2,
        available: 0,
    }));
    telemetry.sample(TimeMs(3), place(5), &probe).unwrap();
    let last = telemetry
        .report(TimeMs(3), place(5))
        .unwrap()
        .last_error
        .unwrap();
    assert_eq!(last.fault, PlaceFault::Space(SpaceError::Inconsistent));
    telemetry
        .note_failure(TimeMs(4), place(5), WishFailure::Full)
        .unwrap();
    let last = telemetry
        .report(TimeMs(4), place(5))
        .unwrap()
        .last_error
        .unwrap();
    assert_eq!(
        (last.fault, last.in_a_row),
        (PlaceFault::Wish(WishFailure::Full), 4)
    );
    // A good reading ends the run of failures; the last error stays shown.
    probe.answer.set(volume(10 * GB, GB));
    telemetry.sample(TimeMs(5), place(5), &probe).unwrap();
    let report = telemetry.report(TimeMs(5), place(5)).unwrap();
    let last = report.last_error.unwrap();
    assert_eq!((last.at, last.in_a_row), (TimeMs(4), 0));
    assert_eq!(report.space.unwrap().1.used(), GB);
}
