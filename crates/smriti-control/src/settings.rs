//! Named settings, changeable at run time. Every threshold, budget, cap, window, share and
//! interval of the controller and its alerts has a key, a documented default and a validated
//! range. A change is a command with who and why, recorded in the control log with its moment;
//! it takes effect at the next call and replays to the same state.

use crate::class::Class;
use crate::error::ConfigProblem;
use crate::window::{DayWindow, MINUTES_PER_DAY};

/// The thresholds of the alerts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlertSettings {
    /// A copy waiting longer than this raises `CopyWaiting`, in ms.
    pub copy_wait_ms: u64,
    /// A place away longer than this raises `PlaceAway`, in ms.
    pub place_away_ms: u64,
    /// This many copies past their check age raise `CheckOverdue`.
    pub check_overdue_copies: u64,
    /// This many objects below target raise `BelowTarget`.
    pub below_target_objects: u64,
    /// A place this many percent used raises `PlaceFilling`.
    pub fill_percent_raise: u64,
    /// `PlaceFilling` may clear below this many percent.
    pub fill_percent_clear: u64,
    /// A forecast of full within this many days raises `PlaceFullSoon`.
    pub full_in_days_raise: u64,
    /// `PlaceFullSoon` may clear above this many days.
    pub full_in_days_clear: u64,
    /// This many errors of a place within the window raise `RepeatedErrors`.
    pub errors_raise: u64,
    /// The window of `RepeatedErrors`, in ms.
    pub error_window_ms: u64,
    /// This many refusals of intake for space raise `IntakeRefused`.
    pub intake_refusals: u64,
    /// An alert clears only after its level stayed calm this long, in ms.
    pub quiet_ms: u64,
    /// Levels watched at once.
    pub keys_max: u64,
}

/// A setting's key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SettingKey {
    /// The share of a class in the cycle.
    Share(Class),
    /// Slots of each class queue.
    QueueSlots,
    /// Jobs held at once.
    JobsMax,
    /// The largest ticket in bytes.
    TicketBytesMax,
    /// Items between progress records.
    CheckpointItems,
    /// The cap on all tickets in bytes a second; 0 is no cap.
    CapBytesPerSecond,
    /// The burst of the cap in bytes.
    CapBurstBytes,
    /// Minutes east of the engine clock's zero for local time.
    OffsetMinutes,
    /// The window of a class; none is always open.
    Window(Class),
    /// An alert threshold, by its index in [`ALERT_NAMES`].
    Alert(usize),
}

/// The names of the alert settings, in the order of [`AlertSettings`]'s fields.
pub const ALERT_NAMES: [&str; 13] = [
    "copy_wait_ms",
    "place_away_ms",
    "check_overdue_copies",
    "below_target_objects",
    "fill_percent_raise",
    "fill_percent_clear",
    "full_in_days_raise",
    "full_in_days_clear",
    "errors_raise",
    "error_window_ms",
    "intake_refusals",
    "quiet_ms",
    "keys_max",
];

/// A day in milliseconds, for ranges.
const DAY_MS: i64 = 86_400_000;

/// Default, least and most of each alert setting, in the order of [`ALERT_NAMES`].
const ALERT_BOUNDS: [(i64, i64, i64); 13] = [
    (DAY_MS, 60_000, 2_592_000_000),
    (DAY_MS, 60_000, 2_592_000_000),
    (1, 1, 1_000_000_000),
    (1, 1, 1_000_000_000),
    (80, 1, 100),
    (75, 0, 99),
    (14, 0, 3_650),
    (21, 0, 3_650),
    (5, 1, 64),
    (3_600_000, 1_000, 2_592_000_000),
    (1, 1, 1_000_000_000),
    (600_000, 0, DAY_MS),
    (256, 1, 65_536),
];

/// A setting's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingValue {
    /// A number.
    Number(i64),
    /// A window, or none for always open.
    Window(Option<DayWindow>),
}

/// A setting as documented: its key, name, default and range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingInfo {
    /// The key.
    pub key: SettingKey,
    /// Its name, as `smriti config get <name>` takes it.
    pub name: String,
    /// Its default.
    pub default: SettingValue,
    /// The least number allowed (numbers only).
    pub min: i64,
    /// The most number allowed (numbers only).
    pub max: i64,
}

/// Why a setting change was refused; nothing changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingProblem {
    /// No setting has this name.
    UnknownName,
    /// A number for a window, or a window for a number.
    WrongKind(SettingKey),
    /// A number outside the range.
    OutOfRange {
        /// The setting.
        key: SettingKey,
        /// The least allowed.
        min: i64,
        /// The most allowed.
        max: i64,
    },
    /// The text does not read as a value.
    BadText,
    /// The burst of a cap that is off: set the rate first.
    CapOff,
    /// A clear threshold on the wrong side of its raise threshold.
    ClearBeyondRaise(SettingKey),
    /// The settings together do not fit.
    Config(ConfigProblem),
}

/// A change of a setting, with who asked and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// The setting.
    pub key: SettingKey,
    /// Its new value.
    pub value: SettingValue,
    /// Who asked.
    pub who: String,
    /// Why.
    pub why: String,
}

impl Default for AlertSettings {
    fn default() -> Self {
        let mut settings = AlertSettings::from_numbers([0; 13]);
        for (index, (default, _, _)) in ALERT_BOUNDS.iter().enumerate() {
            settings.set_number(index, u64::try_from(*default).unwrap_or(0));
        }
        settings
    }
}

impl AlertSettings {
    /// Settings from numbers in the order of [`ALERT_NAMES`].
    const fn from_numbers(numbers: [u64; 13]) -> AlertSettings {
        let [a, b, c, d, e, f, g, h, i, j, k, l, m] = numbers;
        AlertSettings {
            copy_wait_ms: a,
            place_away_ms: b,
            check_overdue_copies: c,
            below_target_objects: d,
            fill_percent_raise: e,
            fill_percent_clear: f,
            full_in_days_raise: g,
            full_in_days_clear: h,
            errors_raise: i,
            error_window_ms: j,
            intake_refusals: k,
            quiet_ms: l,
            keys_max: m,
        }
    }

    /// The numbers in the order of [`ALERT_NAMES`].
    #[must_use]
    pub const fn numbers(&self) -> [u64; 13] {
        [
            self.copy_wait_ms,
            self.place_away_ms,
            self.check_overdue_copies,
            self.below_target_objects,
            self.fill_percent_raise,
            self.fill_percent_clear,
            self.full_in_days_raise,
            self.full_in_days_clear,
            self.errors_raise,
            self.error_window_ms,
            self.intake_refusals,
            self.quiet_ms,
            self.keys_max,
        ]
    }

    /// Sets the number at `index` of [`ALERT_NAMES`].
    pub fn set_number(&mut self, index: usize, value: u64) {
        let mut numbers = self.numbers();
        if let Some(slot) = numbers.get_mut(index) {
            *slot = value;
        }
        *self = AlertSettings::from_numbers(numbers);
    }

    /// Checks every number is in its range and the clear thresholds lie on the calm side.
    ///
    /// # Errors
    /// The first problem.
    pub fn check(&self) -> Result<(), SettingProblem> {
        for (index, number) in self.numbers().into_iter().enumerate() {
            let key = SettingKey::Alert(index);
            let _checked = in_range(key, i64::try_from(number).unwrap_or(i64::MAX))?;
        }
        if self.fill_percent_clear > self.fill_percent_raise {
            return Err(SettingProblem::ClearBeyondRaise(SettingKey::Alert(5)));
        }
        if self.full_in_days_clear < self.full_in_days_raise {
            return Err(SettingProblem::ClearBeyondRaise(SettingKey::Alert(7)));
        }
        Ok(())
    }
}

impl SettingKey {
    /// Every key, in the order of the documentation.
    #[must_use]
    pub fn all() -> Vec<SettingKey> {
        let mut keys: Vec<SettingKey> = Class::ALL.into_iter().map(SettingKey::Share).collect();
        keys.extend([
            SettingKey::QueueSlots,
            SettingKey::JobsMax,
            SettingKey::TicketBytesMax,
            SettingKey::CheckpointItems,
            SettingKey::CapBytesPerSecond,
            SettingKey::CapBurstBytes,
            SettingKey::OffsetMinutes,
        ]);
        keys.extend(Class::ALL.into_iter().map(SettingKey::Window));
        keys.extend((0..ALERT_NAMES.len()).map(SettingKey::Alert));
        keys
    }

    /// The name of the key.
    #[must_use]
    pub fn name(self) -> String {
        match self {
            SettingKey::Share(class) => format!("share.{}", class.name()),
            SettingKey::QueueSlots => "queue_slots".to_owned(),
            SettingKey::JobsMax => "jobs_max".to_owned(),
            SettingKey::TicketBytesMax => "ticket_bytes_max".to_owned(),
            SettingKey::CheckpointItems => "checkpoint_items".to_owned(),
            SettingKey::CapBytesPerSecond => "cap.bytes_per_second".to_owned(),
            SettingKey::CapBurstBytes => "cap.burst_bytes".to_owned(),
            SettingKey::OffsetMinutes => "offset_minutes".to_owned(),
            SettingKey::Window(class) => format!("window.{}", class.name()),
            SettingKey::Alert(index) => {
                format!("alert.{}", ALERT_NAMES.get(index).copied().unwrap_or("?"))
            }
        }
    }

    /// The key of a name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<SettingKey> {
        SettingKey::all().into_iter().find(|key| key.name() == name)
    }

    /// The documented default and range.
    #[must_use]
    pub fn info(self) -> SettingInfo {
        let (default, min, max) = number_bounds(self);
        let default = match self {
            SettingKey::Window(_) => SettingValue::Window(None),
            SettingKey::Share(_)
            | SettingKey::QueueSlots
            | SettingKey::JobsMax
            | SettingKey::TicketBytesMax
            | SettingKey::CheckpointItems
            | SettingKey::CapBytesPerSecond
            | SettingKey::CapBurstBytes
            | SettingKey::OffsetMinutes
            | SettingKey::Alert(_) => SettingValue::Number(default),
        };
        SettingInfo {
            key: self,
            name: self.name(),
            default,
            min,
            max,
        }
    }
}

/// Default, least and most of a number setting; zeros for a window.
fn number_bounds(key: SettingKey) -> (i64, i64, i64) {
    let minutes = i64::from(MINUTES_PER_DAY).saturating_sub(1);
    match key {
        SettingKey::Share(class) => (share_default(class), 1, 16),
        SettingKey::QueueSlots => (8_192, 1, 1_000_000),
        SettingKey::JobsMax => (64, 1, 100_000),
        SettingKey::TicketBytesMax => (68_719_476_736, 1, 1_099_511_627_776),
        SettingKey::CheckpointItems => (256, 1, 1_000_000),
        SettingKey::CapBytesPerSecond => (0, 0, 1_000_000_000_000),
        SettingKey::CapBurstBytes => (1_048_576, 1, 1_000_000_000_000),
        SettingKey::OffsetMinutes => (0, minutes.saturating_neg(), minutes),
        SettingKey::Window(_) => (0, 0, 0),
        SettingKey::Alert(index) => ALERT_BOUNDS.get(index).copied().unwrap_or((0, 0, 0)),
    }
}

/// The default share of a class.
const fn share_default(class: Class) -> i64 {
    match class {
        Class::New => 4,
        Class::Person | Class::Repair => 2,
        Class::Check | Class::Sync => 1,
    }
}

/// The default of a number setting.
#[must_use]
pub fn default_number(key: SettingKey) -> u64 {
    let (default, _, _) = number_bounds(key);
    u64::try_from(default).unwrap_or(0)
}

/// Checks a number is in the range of its key.
///
/// # Errors
/// [`SettingProblem::OutOfRange`].
pub fn in_range(key: SettingKey, number: i64) -> Result<i64, SettingProblem> {
    let (_, min, max) = number_bounds(key);
    if (min..=max).contains(&number) {
        Ok(number)
    } else {
        Err(SettingProblem::OutOfRange { key, min, max })
    }
}

/// The text of a value: a number, `HH:MM-HH:MM`, or `none`.
#[must_use]
pub fn value_text(value: SettingValue) -> String {
    match value {
        SettingValue::Number(number) => number.to_string(),
        SettingValue::Window(None) => "none".to_owned(),
        SettingValue::Window(Some(window)) => {
            let clock = |minute: u16| {
                let (hour, rest) = (minute.checked_div(60), minute.checked_rem(60));
                format!("{:02}:{:02}", hour.unwrap_or(0), rest.unwrap_or(0))
            };
            format!("{}-{}", clock(window.start), clock(window.end))
        }
    }
}

/// The value of a text for a key.
///
/// # Errors
/// [`SettingProblem::BadText`].
pub fn parse_value(key: SettingKey, text: &str) -> Result<SettingValue, SettingProblem> {
    if let SettingKey::Window(_) = key {
        if text == "none" {
            return Ok(SettingValue::Window(None));
        }
        let (start, end) = text.split_once('-').ok_or(SettingProblem::BadText)?;
        let window = DayWindow {
            start: minute_of(start)?,
            end: minute_of(end)?,
        };
        return Ok(SettingValue::Window(Some(window)));
    }
    text.parse::<i64>()
        .map(SettingValue::Number)
        .map_err(|_| SettingProblem::BadText)
}

/// The minute of the day of `HH:MM`.
fn minute_of(text: &str) -> Result<u16, SettingProblem> {
    let (hour, minute) = text.split_once(':').ok_or(SettingProblem::BadText)?;
    let hour: u16 = hour.parse().map_err(|_| SettingProblem::BadText)?;
    let minute: u16 = minute.parse().map_err(|_| SettingProblem::BadText)?;
    if hour >= 24 || minute >= 60 {
        return Err(SettingProblem::BadText);
    }
    Ok(hour.saturating_mul(60).saturating_add(minute))
}

#[cfg(test)]
mod tests {
    use super::{AlertSettings, SettingKey, SettingValue, parse_value, value_text};

    // covers: REQ-SETTING-001
    #[test]
    fn every_setting_has_a_name_a_default_in_range_and_reads_back() {
        for key in SettingKey::all() {
            let info = key.info();
            assert_eq!(SettingKey::from_name(&info.name), Some(key));
            if let SettingValue::Number(default) = info.default {
                assert!((info.min..=info.max).contains(&default), "{info:?}");
            }
            let text = value_text(info.default);
            assert_eq!(parse_value(key, &text), Ok(info.default));
        }
        assert_eq!(AlertSettings::default().check(), Ok(()));
        let window = parse_value(
            SettingKey::Window(crate::class::Class::Check),
            "01:00-05:30",
        );
        assert_eq!(value_text(window.unwrap()), "01:00-05:30");
    }
}
