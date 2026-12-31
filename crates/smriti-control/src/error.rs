//! The typed errors of the controller. A refused command changed nothing.

use std::fmt;

use crate::class::Class;
use crate::job::{JobId, JobState};

/// A setting the controller cannot run with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConfigProblem {
    /// A class has share 0: it would never get a turn (guarantee 8).
    ZeroShare(Class),
    /// A class queue of 0 slots.
    ZeroQueue,
    /// A cap of 0 bytes a second: nothing could ever move.
    ZeroRate,
    /// A burst smaller than one byte.
    ZeroBurst,
    /// No ticket could be bigger than 0 bytes.
    ZeroTicketMax,
    /// A time window that starts where it ends, or lies outside one day.
    BadWindow,
    /// Two window rules for one class or one place.
    DuplicateWindowRule,
    /// A local-time offset of more than a day.
    BadOffset,
    /// A job table of 0 jobs.
    ZeroJobs,
    /// A progress record after every 0 items.
    ZeroCheckpoint,
}

/// Why a command to the controller was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ControlError {
    /// No job has this id.
    UnknownJob(JobId),
    /// The job is over (finished or cancelled) or being cancelled: it takes no new work.
    JobOver {
        /// The job.
        job: JobId,
        /// Its state.
        state: JobState,
    },
    /// The class's queue is full: backpressure, never growth.
    QueueFull(Class),
    /// The job table is full; close or forget finished jobs first.
    JobTableFull,
    /// A ticket bigger than the configured largest ticket.
    TicketTooLarge {
        /// Its size.
        bytes: u64,
        /// The largest allowed.
        max: u64,
    },
    /// The ticket is already queued or running.
    DuplicateTicket,
    /// No ticket of this job and item is running.
    NotRunning,
    /// A setting that does not fit.
    Config(ConfigProblem),
    /// A setting change that does not fit.
    Setting(crate::settings::SettingProblem),
    /// The control log does not read back: a record number skipped or a record that cannot be.
    Log(LogProblem),
}

/// What is wrong with the control log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LogProblem {
    /// A record number other than the next one.
    Gap {
        /// The number expected.
        expected: u64,
        /// The number found.
        found: u64,
    },
    /// A record about a job that was never opened.
    UnknownJob(JobId),
    /// A job opened twice.
    Reopened(JobId),
    /// A setting change that does not fit.
    Setting(crate::settings::SettingProblem),
    /// A line that is not a record, followed by good lines: not a torn tail but damage.
    Damaged {
        /// The line, from 1.
        line: u64,
    },
}

impl fmt::Display for ControlError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ControlError::UnknownJob(job) => write!(formatter, "no job {}", job.0),
            ControlError::JobOver { job, state } => {
                write!(formatter, "job {} is {}", job.0, state.name())
            }
            ControlError::QueueFull(class) => write!(formatter, "queue {} full", class.name()),
            ControlError::JobTableFull => write!(formatter, "job table full"),
            ControlError::TicketTooLarge { bytes, max } => {
                write!(formatter, "ticket of {bytes} bytes; at most {max}")
            }
            ControlError::DuplicateTicket => write!(formatter, "ticket already queued or running"),
            ControlError::NotRunning => write!(formatter, "ticket not running"),
            ControlError::Config(problem) => write!(formatter, "settings: {problem:?}"),
            ControlError::Log(problem) => write!(formatter, "control log: {problem:?}"),
            ControlError::Setting(problem) => write!(formatter, "setting: {problem:?}"),
        }
    }
}

impl std::error::Error for ControlError {}
