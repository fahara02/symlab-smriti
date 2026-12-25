//! Growth and the forecast: a straight line fitted by least squares to the used bytes of the
//! samples inside a stated window, in integer arithmetic. "Full in N days" is the available
//! space over the growth per day, rounded down, and always shown with the window it came from.

use smriti_core::TimeMs;

/// Milliseconds in a day.
const MS_PER_DAY: i128 = 86_400_000;

/// One reading of the used bytes of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// When.
    pub at: TimeMs,
    /// Bytes used.
    pub used: u64,
}

/// The growth of a place over a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Growth {
    /// Bytes a day, by the fitted line; negative when the place shrinks.
    pub per_day: i64,
    /// The first sample used.
    pub from: TimeMs,
    /// The last sample used.
    pub to: TimeMs,
    /// Samples used.
    pub samples: u64,
}

/// Why no growth or forecast can be given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoForecast {
    /// Fewer than two samples at different moments inside the window.
    TooFewSamples,
    /// No space reading yet.
    NoSpace,
    /// The numbers do not fit the arithmetic.
    OutOfRange,
}

/// The forecast of a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forecast {
    /// At the growth measured, the available space is used up in this many whole days.
    FullIn {
        /// Whole days.
        days: u64,
        /// The growth it comes from, with its window.
        growth: Growth,
    },
    /// The place does not grow in the window: no end in sight.
    NotGrowing(Growth),
    /// No forecast.
    Unknown(NoForecast),
}

/// Sums of a least-squares fit.
#[derive(Default)]
struct Sums {
    n: i128,
    x: i128,
    y: i128,
    xy: i128,
    xx: i128,
}

impl Sums {
    /// Adds one point; none when a sum would overflow.
    fn add(self, x: i128, y: i128) -> Option<Sums> {
        Some(Sums {
            n: self.n.checked_add(1)?,
            x: self.x.checked_add(x)?,
            y: self.y.checked_add(y)?,
            xy: self.xy.checked_add(x.checked_mul(y)?)?,
            xx: self.xx.checked_add(x.checked_mul(x)?)?,
        })
    }

    /// The slope in bytes a day.
    fn per_day(&self) -> Result<i128, NoForecast> {
        let range = NoForecast::OutOfRange;
        let spread = self.n.checked_mul(self.xx).ok_or(range)?;
        let spread = spread
            .checked_sub(self.x.checked_mul(self.x).ok_or(range)?)
            .ok_or(range)?;
        if spread <= 0 {
            return Err(NoForecast::TooFewSamples);
        }
        let joint = self.n.checked_mul(self.xy).ok_or(range)?;
        let joint = joint
            .checked_sub(self.x.checked_mul(self.y).ok_or(range)?)
            .ok_or(range)?;
        let scaled = joint.checked_mul(MS_PER_DAY).ok_or(range)?;
        scaled.checked_div(spread).ok_or(range)
    }
}

/// The growth over the samples taken at or after `since`.
///
/// # Errors
/// [`NoForecast::TooFewSamples`] or [`NoForecast::OutOfRange`].
pub fn growth(samples: &[Sample], since: TimeMs) -> Result<Growth, NoForecast> {
    let inside: Vec<&Sample> = samples.iter().filter(|s| s.at >= since).collect();
    let (Some(first), Some(last)) = (inside.first(), inside.last()) else {
        return Err(NoForecast::TooFewSamples);
    };
    let mut sums = Sums::default();
    for sample in &inside {
        let x = i128::from(sample.at.since(first.at).0);
        sums = sums
            .add(x, i128::from(sample.used))
            .ok_or(NoForecast::OutOfRange)?;
    }
    let per_day = i64::try_from(sums.per_day()?).map_err(|_| NoForecast::OutOfRange)?;
    Ok(Growth {
        per_day,
        from: first.at,
        to: last.at,
        samples: u64::try_from(inside.len()).unwrap_or(u64::MAX),
    })
}

/// The forecast for `available` bytes at a growth.
#[must_use]
pub fn forecast(available: u64, growth: Growth) -> Forecast {
    match u64::try_from(growth.per_day) {
        Ok(per_day) if per_day > 0 => Forecast::FullIn {
            days: available.checked_div(per_day).unwrap_or(0),
            growth,
        },
        Ok(_) | Err(_) => Forecast::NotGrowing(growth),
    }
}

#[cfg(test)]
mod tests {
    use super::{Forecast, NoForecast, Sample, forecast, growth};
    use smriti_core::TimeMs;

    const DAY: u64 = 86_400_000;

    // covers: REQ-TELEMETRY-002
    #[test]
    fn a_steady_growth_is_fitted_and_forecast_with_its_window() {
        let samples: Vec<Sample> = (0..10)
            .map(|day| Sample {
                at: TimeMs(day * DAY),
                used: 1_000 + day * 50 + (day % 2) * 4,
            })
            .collect();
        let all = growth(&samples, TimeMs(0)).unwrap();
        assert!((49..=51).contains(&all.per_day), "{all:?}");
        let late = growth(&samples, TimeMs(5 * DAY)).unwrap();
        assert_eq!(
            (late.from, late.to, late.samples),
            (TimeMs(5 * DAY), TimeMs(9 * DAY), 5)
        );
        match forecast(1_000, all) {
            Forecast::FullIn { days, growth } => {
                assert!((19..=20).contains(&days));
                assert_eq!(growth, all);
            }
            other @ (Forecast::NotGrowing(_) | Forecast::Unknown(_)) => panic!("{other:?}"),
        }
        assert_eq!(
            growth(&samples[..1], TimeMs(0)),
            Err(NoForecast::TooFewSamples)
        );
        let flat = [
            samples[0],
            Sample {
                at: TimeMs(DAY),
                used: 900,
            },
        ];
        let shrinking = growth(&flat, TimeMs(0)).unwrap();
        assert_eq!(forecast(5, shrinking), Forecast::NotGrowing(shrinking));
    }
}
