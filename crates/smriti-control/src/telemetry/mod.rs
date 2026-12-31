//! Place telemetry: used, free and total bytes per place, growth per day from samples kept in a
//! bounded ring, the last error per place, and a forecast "full in N days" with its window.
//! Pure but for the probes the host passes: every call brings the engine's moment.

pub mod growth;
pub mod space;

use std::collections::{BTreeMap, VecDeque};

use smriti_core::{DurationMs, PlaceId, TimeMs, WishFailure};

use growth::{Forecast, Growth, NoForecast, Sample};
use space::{Space, SpaceError, SpaceProbe};

/// The settings of the telemetry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TelemetryConfig {
    /// Places followed at most.
    pub places_max: u64,
    /// Samples kept per place: the ring's size.
    pub samples_max: u64,
    /// A sample is kept only this long after the last one kept; the latest reading is always
    /// shown.
    pub spacing: DurationMs,
    /// The window of the growth and the forecast, back from the present moment.
    pub window: DurationMs,
}

impl Default for TelemetryConfig {
    fn default() -> Self {
        TelemetryConfig {
            places_max: 64,
            samples_max: 720,
            spacing: DurationMs(3_600_000),
            window: DurationMs(2_592_000_000),
        }
    }
}

/// Why the telemetry refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum TelemetryError {
    /// More places than the table holds.
    TooManyPlaces,
    /// A ring of 0 samples, or a table of 0 places.
    ZeroSize,
}

/// A failure seen at a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlaceFault {
    /// Its space could not be read.
    Space(SpaceError),
    /// A wish at it failed, as the engine reported.
    Wish(WishFailure),
}

/// The last failure of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LastError {
    /// When.
    pub at: TimeMs,
    /// What.
    pub fault: PlaceFault,
    /// Failures in a row up to it, since the last good reading.
    pub in_a_row: u64,
}

/// What the telemetry shows of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaceReport {
    /// The place.
    pub place: PlaceId,
    /// Its latest space and when it was read.
    pub space: Option<(TimeMs, Space)>,
    /// Its growth over the window.
    pub growth: Result<Growth, NoForecast>,
    /// Its forecast.
    pub forecast: Forecast,
    /// The window asked for: from this moment to the present.
    pub window_from: TimeMs,
    /// Its last failure.
    pub last_error: Option<LastError>,
}

/// The series of one place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Series {
    latest: Option<(TimeMs, Space)>,
    ring: VecDeque<Sample>,
    last_error: Option<LastError>,
    error_times: VecDeque<TimeMs>,
}

/// Moments of failures kept per place, for "N errors in a window".
const ERROR_TIMES_MAX: usize = 64;

/// The telemetry of every place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Telemetry {
    config: TelemetryConfig,
    places: BTreeMap<PlaceId, Series>,
}

impl Telemetry {
    /// Telemetry with no place yet.
    ///
    /// # Errors
    /// [`TelemetryError::ZeroSize`].
    pub fn new(config: TelemetryConfig) -> Result<Telemetry, TelemetryError> {
        if config.places_max == 0 || config.samples_max == 0 {
            return Err(TelemetryError::ZeroSize);
        }
        Ok(Telemetry {
            config,
            places: BTreeMap::new(),
        })
    }

    /// The series of a place, made when there is room.
    fn series(&mut self, place: PlaceId) -> Result<&mut Series, TelemetryError> {
        let held = u64::try_from(self.places.len()).unwrap_or(u64::MAX);
        if !self.places.contains_key(&place) && held >= self.config.places_max {
            return Err(TelemetryError::TooManyPlaces);
        }
        Ok(self.places.entry(place).or_default())
    }

    /// Asks a probe for the space of a place and records the answer.
    ///
    /// # Errors
    /// [`TelemetryError::TooManyPlaces`].
    pub fn sample(
        &mut self,
        now: TimeMs,
        place: PlaceId,
        probe: &dyn SpaceProbe,
    ) -> Result<(), TelemetryError> {
        let reading = probe.space().and_then(Space::check);
        self.record(now, place, reading)
    }

    /// Records a reading of the space of a place: a good one becomes the latest, and a sample
    /// when the spacing has passed; a failure becomes the last error.
    ///
    /// # Errors
    /// [`TelemetryError::TooManyPlaces`].
    pub fn record(
        &mut self,
        now: TimeMs,
        place: PlaceId,
        reading: Result<Space, SpaceError>,
    ) -> Result<(), TelemetryError> {
        let (spacing, ring_max) = (self.config.spacing, self.config.samples_max);
        let series = self.series(place)?;
        match reading {
            Ok(space) => {
                series.latest = Some((now, space));
                if let Some(error) = &mut series.last_error {
                    error.in_a_row = 0;
                }
                keep_sample(
                    series,
                    Sample {
                        at: now,
                        used: space.used(),
                    },
                    (spacing, ring_max),
                );
            }
            Err(error) => note(series, now, PlaceFault::Space(error)),
        }
        Ok(())
    }

    /// Records a failure of a wish at a place, as the engine reported it.
    ///
    /// # Errors
    /// [`TelemetryError::TooManyPlaces`].
    pub fn note_failure(
        &mut self,
        now: TimeMs,
        place: PlaceId,
        failure: WishFailure,
    ) -> Result<(), TelemetryError> {
        note(self.series(place)?, now, PlaceFault::Wish(failure));
        Ok(())
    }

    /// What the telemetry shows of a place at `now`; none for a place never recorded.
    #[must_use]
    pub fn report(&self, now: TimeMs, place: PlaceId) -> Option<PlaceReport> {
        let series = self.places.get(&place)?;
        let window_from = now.before(self.config.window);
        let samples: Vec<Sample> = series.ring.iter().copied().collect();
        let growth = growth::growth(&samples, window_from);
        let forecast = match (series.latest, growth) {
            (Some((_, space)), Ok(found)) => growth::forecast(space.available, found),
            (None, _) => Forecast::Unknown(NoForecast::NoSpace),
            (Some(_), Err(why)) => Forecast::Unknown(why),
        };
        Some(PlaceReport {
            place,
            space: series.latest,
            growth,
            forecast,
            window_from,
            last_error: series.last_error,
        })
    }

    /// Failures of a place at or after `since`, counting at most the last 64.
    #[must_use]
    pub fn errors_since(&self, place: PlaceId, since: TimeMs) -> u64 {
        let Some(series) = self.places.get(&place) else {
            return 0;
        };
        let count = series.error_times.iter().filter(|at| **at >= since).count();
        u64::try_from(count).unwrap_or(u64::MAX)
    }

    /// The places followed, by id.
    pub fn places(&self) -> impl Iterator<Item = PlaceId> + '_ {
        self.places.keys().copied()
    }

    /// What the telemetry shows of every place, by place id.
    #[must_use]
    pub fn reports(&self, now: TimeMs) -> Vec<PlaceReport> {
        let places = self.places.keys();
        places
            .filter_map(|place| self.report(now, *place))
            .collect()
    }
}

/// Keeps a sample when the spacing has passed since the last one kept, dropping the oldest
/// when the ring is full.
fn keep_sample(series: &mut Series, sample: Sample, (spacing, ring_max): (DurationMs, u64)) {
    let spaced = series
        .ring
        .back()
        .is_none_or(|last| sample.at.since(last.at) >= spacing);
    if !spaced {
        return;
    }
    let max = usize::try_from(ring_max).unwrap_or(usize::MAX);
    while series.ring.len() >= max {
        let _oldest = series.ring.pop_front();
    }
    series.ring.push_back(sample);
}

/// Notes a failure as the last error.
fn note(series: &mut Series, at: TimeMs, fault: PlaceFault) {
    while series.error_times.len() >= ERROR_TIMES_MAX {
        let _oldest = series.error_times.pop_front();
    }
    series.error_times.push_back(at);
    let before = series.last_error.map_or(0, |error| error.in_a_row);
    series.last_error = Some(LastError {
        at,
        fault,
        in_a_row: before.saturating_add(1),
    });
}
