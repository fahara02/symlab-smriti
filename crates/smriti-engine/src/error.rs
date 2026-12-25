//! What can stop the engine. Faults of places are answers to the core, not errors; an error
//! here means the engine cannot go on as asked.

use std::{fmt, io};

use smriti_core::{Answer, DecodeError, InternalFault, PlaceId, SettingsProblem, Stop};
use smriti_layout::LayoutError;
use smriti_store::PlaceError;

use crate::anchor::{HeadChoice, HeadSituation};
use crate::corrections::CorrectionRefusal;

/// Why the engine stopped.
#[derive(Debug)]
pub enum EngineError {
    /// The settings are not valid.
    Settings(Vec<SettingsProblem>),
    /// A place could not be opened or made.
    Place {
        /// The place.
        place: PlaceId,
        /// What it said.
        error: PlaceError,
    },
    /// The folder is a place, but not the one configured.
    WrongPlace {
        /// The configured id.
        expected: PlaceId,
        /// The id written on the folder.
        found: smriti_store::PlaceId,
    },
    /// The layout could not be read or written.
    Layout(LayoutError),
    /// The journals could not be listed.
    Journal(PlaceError),
    /// The engine's own folder failed.
    Home {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
    /// The archive refused a command the engine had to give.
    Refused {
        /// The command.
        what: &'static str,
        /// The archive's answer.
        answer: Answer,
    },
    /// The archive met a broken rule of its own; it opens again from its files.
    Fault(InternalFault),
    /// An index record did not read back: a bug, reported.
    Index(DecodeError),
    /// The merge of the journals stopped for a person.
    Stopped(Stop),
    /// The journal does not reach the head file anchored outside: opening is refused, and a
    /// person chooses among the situation's choices.
    Head(Box<HeadSituation>),
    /// A choice the situation does not allow.
    HeadChoiceNotAllowed {
        /// The situation.
        situation: Box<HeadSituation>,
        /// The choice.
        choice: HeadChoice,
    },
    /// The files no longer show the situation the person decided about.
    HeadChanged {
        /// The situation they saw.
        seen: Box<HeadSituation>,
        /// The situation now; none when the journal reaches the head again.
        now: Option<Box<HeadSituation>>,
    },
    /// A correction the index does not allow.
    Correction(CorrectionRefusal),
}

impl EngineError {
    /// Wraps an error of the engine's own folder with what was being done.
    pub fn home(operation: &'static str) -> impl FnOnce(io::Error) -> EngineError {
        move |error| EngineError::Home { operation, error }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::Settings(problems) => write!(formatter, "settings: {problems:?}"),
            EngineError::Place { place, error } => write!(formatter, "place {place:?}: {error}"),
            EngineError::WrongPlace { expected, found } => {
                write!(formatter, "folder is place {found}, not {expected:?}")
            }
            EngineError::Layout(error) => write!(formatter, "layout: {error}"),
            EngineError::Journal(error) => write!(formatter, "journal: {error}"),
            EngineError::Home { operation, error } => write!(formatter, "{operation}: {error}"),
            EngineError::Refused { what, answer } => write!(formatter, "{what}: {answer:?}"),
            EngineError::Fault(fault) => write!(formatter, "archive fault: {fault:?}"),
            EngineError::Index(error) => write!(formatter, "index record: {error:?}"),
            EngineError::Stopped(stop) => write!(formatter, "merge stopped: {stop:?}"),
            EngineError::Head(situation) => write!(
                formatter,
                "journal does not reach its head: {situation:?}; choices {:?}",
                situation.choices()
            ),
            EngineError::HeadChoiceNotAllowed { situation, choice } => {
                write!(formatter, "{choice:?} is not allowed when {situation:?}")
            }
            EngineError::HeadChanged { seen, now } => {
                write!(formatter, "head situation changed from {seen:?} to {now:?}")
            }
            EngineError::Correction(refusal) => write!(formatter, "correction: {refusal:?}"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<LayoutError> for EngineError {
    fn from(error: LayoutError) -> Self {
        EngineError::Layout(error)
    }
}

impl From<DecodeError> for EngineError {
    fn from(error: DecodeError) -> Self {
        EngineError::Index(error)
    }
}
