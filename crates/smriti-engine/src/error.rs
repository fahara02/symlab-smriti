//! What can stop the engine. Faults of places are answers to the core, not errors; an error
//! here means the engine cannot go on as asked.

use std::{fmt, io};

use smriti_core::{
    Answer, DecodeError, InternalFault, LabelProblem, PlaceId, SettingsProblem, Stop,
};

use crate::kinds::{ChoiceKind, ConflictKind};
use smriti_layout::LayoutError;
use smriti_store::{PlaceError, VolumeError};

use crate::anchor::{HeadChoice, HeadSituation};
use crate::corrections::CorrectionRefusal;

/// Why the engine stopped.
#[derive(Debug)]
#[non_exhaustive]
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
    /// An S3-compatible place refused before anything was sent to the store.
    S3 {
        /// The place.
        place: PlaceId,
        /// Why.
        refusal: crate::s3::S3Refusal,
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
    /// The merge of the journals stopped for a person: see `conflicts` and `resolve`.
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
    /// A person's resolution cannot be carried out as asked.
    Resolve(ResolveError),
    /// Labels that are not valid, or that would leave an object more than it may carry.
    Labels(LabelProblem),
    /// A removable volume's label, manifest or files failed.
    Volume(VolumeError),
    /// The id is not one of the engine's removable volumes.
    NotAVolume(PlaceId),
    /// A volume of ours, but not one the engine was configured with.
    VolumeNotConfigured(PlaceId),
    /// The volume is attached already; detach it first.
    VolumeAttached(PlaceId),
    /// Only a volume with no label may be labelled; this one is ours or another archive's.
    VolumeNotBlank,
    /// A change of the volume settings or custody was refused.
    VolumeSetting(crate::volume_settings::SettingProblem),
    /// A record of the volume log could not be read at any place.
    VolumeLogUnreadable(smriti_store::Key),
    /// The key ring refused: a tenant's key, its escrow, or a key to destroy.
    Keys(crate::keyring::KeyError),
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
            EngineError::S3 { place, refusal } => write!(formatter, "place {place:?}: {refusal}"),
            EngineError::Keys(error) => write!(formatter, "keys: {error}"),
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
            EngineError::Resolve(error) => write!(formatter, "cannot resolve: {error}"),
            EngineError::Labels(problem) => write!(formatter, "labels: {problem:?}"),
            EngineError::Volume(error) => write!(formatter, "volume: {error}"),
            EngineError::NotAVolume(place) => write!(formatter, "{place:?} is not a volume"),
            EngineError::VolumeNotConfigured(place) => {
                write!(formatter, "volume {place:?} is not configured")
            }
            EngineError::VolumeAttached(place) => write!(formatter, "{place:?} is attached"),
            EngineError::VolumeNotBlank => write!(formatter, "the volume has a label"),
            EngineError::VolumeSetting(problem) => write!(formatter, "volume setting: {problem:?}"),
            EngineError::VolumeLogUnreadable(key) => write!(formatter, "volume log {key} lost"),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<LayoutError> for EngineError {
    fn from(error: LayoutError) -> Self {
        EngineError::Layout(error)
    }
}

impl From<VolumeError> for EngineError {
    fn from(error: VolumeError) -> Self {
        EngineError::Volume(error)
    }
}

impl From<DecodeError> for EngineError {
    fn from(error: DecodeError) -> Self {
        EngineError::Index(error)
    }
}

/// Why a person's resolution cannot be carried out. Each says what would be allowed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolveError {
    /// No open conflict has this id.
    NoSuchConflict {
        /// The id given.
        id: String,
        /// The ids of the open conflicts.
        open: Vec<String>,
    },
    /// The choice does not fit the conflict's kind.
    ChoiceNotAllowed {
        /// The conflict.
        id: String,
        /// Its kind.
        kind: ConflictKind,
        /// The choice given.
        choice: ChoiceKind,
        /// The choices that fit, the recommended one first.
        allowed: Vec<ChoiceKind>,
    },
    /// Keeping both readings is not possible: a reading adds a fact that is not a correction.
    NotOnlyCorrections {
        /// The conflict.
        id: String,
    },
    /// The chosen place has no sound reading of the record.
    NoSoundReading {
        /// The conflict.
        id: String,
        /// The place chosen.
        place: PlaceId,
        /// The places with a sound reading.
        sound_at: Vec<PlaceId>,
    },
    /// The place to restore from has no sound reading of the record, or is not a place.
    RestoreSourceUnfit {
        /// The conflict.
        id: String,
    },
    /// Nobody was named as deciding.
    NoDecider,
    /// The conflict was resolved before with another choice; nothing is open to change.
    AlreadyResolved {
        /// The conflict.
        id: String,
        /// The earlier choice.
        choice: ChoiceKind,
        /// Who made it.
        by: String,
    },
    /// A file of the resolution could not be written.
    CannotWrite {
        /// Which file.
        what: &'static str,
    },
    /// A key could not be made: a bug, reported.
    NoKey {
        /// For what.
        what: &'static str,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::NoSuchConflict { id, open } => {
                write!(formatter, "no open conflict {id}; open conflicts: {open:?}")
            }
            ResolveError::ChoiceNotAllowed {
                id,
                kind,
                choice,
                allowed,
            } => write!(
                formatter,
                "{choice:?} does not fit {id} ({kind:?}); allowed: {allowed:?}"
            ),
            ResolveError::NoSoundReading {
                id,
                place,
                sound_at,
            } => write!(
                formatter,
                "{id}: no sound reading at {place:?}; sound at {sound_at:?}"
            ),
            ResolveError::NotOnlyCorrections { .. }
            | ResolveError::RestoreSourceUnfit { .. }
            | ResolveError::NoDecider
            | ResolveError::AlreadyResolved { .. }
            | ResolveError::CannotWrite { .. }
            | ResolveError::NoKey { .. } => self.fmt_plain(formatter),
        }
    }
}

impl ResolveError {
    /// The shorter messages.
    fn fmt_plain(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ResolveError::NotOnlyCorrections { id } => {
                write!(
                    formatter,
                    "{id}: KeepBoth fits only readings that differ by corrections"
                )
            }
            ResolveError::RestoreSourceUnfit { id } => {
                write!(formatter, "{id}: nothing to restore")
            }
            ResolveError::NoDecider => write!(formatter, "say who decides"),
            ResolveError::AlreadyResolved { id, choice, by } => {
                write!(
                    formatter,
                    "{id} was already resolved with {choice:?} by {by}"
                )
            }
            ResolveError::CannotWrite { what } => write!(formatter, "cannot write the {what}"),
            ResolveError::NoKey { what } => write!(formatter, "no key for the {what}"),
            ResolveError::NoSuchConflict { .. }
            | ResolveError::ChoiceNotAllowed { .. }
            | ResolveError::NoSoundReading { .. } => Ok(()),
        }
    }
}
