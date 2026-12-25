//! # smriti-control
//!
//! Process control for a Smriti engine. The host (the daemon of the command-line program, the
//! control API) holds one [`Control`] and routes every piece of work through it:
//!
//! - **Jobs** ([`JobKind`]: an adopt, a fetch-back, a repair sweep, a sync, a check sweep) with
//!   ids, progress (items and bytes done of the total) and an [`Eta`] from the rate measured
//!   while they ran.
//! - **Pause, resume and cancel** per job, per class and for everything ([`Target`]). Cancel
//!   keeps what finished and never stops a ticket that started, so nothing is left half done.
//! - **Priority classes** ([`Class`]) that map onto the core's scheduler classes, served by one
//!   cycle of shares with a stated wait bound per class ([`ClassBound`]), so no class starves.
//! - **A bandwidth cap** ([`Cap`]): a token bucket on the engine's own clock, for all tickets
//!   and per place.
//! - **Time windows** ([`WindowRule`]) per class or per place, in local time by a stated offset.
//! - **A health gate** ([`HealthProbe`]) that holds chosen classes while it fails, with a typed
//!   [`GateReason`].
//! - **A control log** ([`LogFile`], [`Persisted`]): every decision is a numbered, checksummed
//!   line, flushed before it is answered, from which the controller is rebuilt after a power
//!   cut.
//! - **Settings changed at run time** ([`SettingKey`], [`Control::set`]): every threshold, cap,
//!   window, share and interval is named, with a default and a range, and a change is recorded
//!   with who and why.
//! - **Alerts** ([`alerts::AlertKind`]): raised once and cleared once, with hysteresis, from
//!   levels the host brings and from the telemetry; an [`alerts::AlertSink`] hook.
//! - **Place telemetry** ([`telemetry::Telemetry`]): used, free and total bytes per place,
//!   growth per day from a bounded ring of samples, the last error per place, and a forecast
//!   "full in N days" with the window it came from.
//!
//! Every call brings the engine's moment; nothing reads a clock, so a manual clock gives the
//! same answers every time.

pub mod alerts;
mod bucket;
mod class;
mod commands;
mod config;
mod control;
mod dispatch;
mod error;
mod gate;
mod job;
mod live;
mod log;
mod record;
mod restore;
mod rota;
mod settings;
pub mod telemetry;
mod window;

pub use bucket::{Bucket, Cap};
pub use class::{Class, ClassSet};
pub use config::ControlConfig;
pub use control::{ClassBound, Control, Hold, JobView, Next, Outcome, Ticket};
pub use error::{ConfigProblem, ControlError, LogProblem};
pub use gate::{GateId, GateReason, GateSpec, GateView, Health, HealthProbe};
pub use job::{Eta, JobId, JobKind, JobSpec, JobState, Progress, eta_of};
pub use live::{ArchiveLevels, PlaceLevels};
pub use log::{CONTROL_LOG, LogError, LogFile, LogOpened, LogOperation, Persisted};
pub use record::{ControlRecord, Numbered, RecordError, Target, decode, encode};
pub use rota::Rota;
pub use settings::{
    ALERT_NAMES, AlertSettings, Change, SettingInfo, SettingKey, SettingProblem, SettingValue,
    default_number, in_range, parse_value, value_text,
};
pub use window::{DayWindow, LocalOffset, MINUTES_PER_DAY, Scope, WindowRule};
