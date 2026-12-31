//! Every way the share lock and the views can fail, as closed sets.

use std::{fmt, io};

use smriti_core::{DecodeError, ObjectId};
use smriti_layout::LayoutError;
use smriti_store::{CloneRefusal, PlaceError};

use crate::lock_file::Holder;

/// Why the share lock failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum LockError {
    /// The host or run name is empty, longer than 128 bytes, or not one plain word.
    BadOwner,
    /// The lock was never taken by this lock.
    NotHeld,
    /// The lock file is gone or names another holder: this lock no longer holds.
    Lost {
        /// What the file says now; none when it is gone.
        now: Option<Holder>,
    },
    /// Our lock went unrenewed for its stale time by the share's clock: another engine may
    /// take it over at any moment, so nothing is switched.
    Stale {
        /// Its age by the share's clock.
        age: std::time::Duration,
    },
    /// The lock changed hands on every attempt to take it.
    Contended,
    /// The share failed.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
}

impl LockError {
    /// Wraps an error of the share with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> LockError {
        move |error| LockError::Io { operation, error }
    }
}

/// A sign that a journal existed, though the place holds no journal record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum JournalSign {
    /// The head file anchored outside the archive exists.
    HeadFile,
    /// The place has a journal folder (empty).
    JournalFolder,
    /// The place holds object folders.
    ObjectFolders,
    /// The index given names objects.
    IndexObjects,
}

/// Why a view was not built or not switched. The view people see is left as it was.
#[derive(Debug)]
#[non_exhaustive]
pub enum ViewError {
    /// The place holds no journal record, but signs of one exist: the view is not built
    /// from bare files.
    JournalMissing {
        /// The signs found.
        signs: Vec<JournalSign>,
    },
    /// The file system refused a reflink, and no person allowed copying.
    ReflinkRefused {
        /// The object.
        object: ObjectId,
        /// Why.
        reason: CloneRefusal,
        /// The system's error code, when there was one.
        os_code: Option<i32>,
    },
    /// The naming rule asks for labels and no label source was given.
    NoLabels,
    /// The lock on the shared folder does not hold.
    Lock(LockError),
    /// The place failed.
    Place(PlaceError),
    /// The layout could not be read.
    Layout(LayoutError),
    /// An index record did not read back.
    Index(DecodeError),
    /// This system cannot switch a view atomically (it has no symbolic links).
    NotOnThisPlatform,
    /// The views folder failed.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
}

impl ViewError {
    /// Wraps an error of the views folder with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> ViewError {
        move |error| ViewError::Io { operation, error }
    }
}

impl fmt::Display for LockError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LockError::BadOwner => write!(formatter, "host or run is not one plain word"),
            LockError::NotHeld => write!(formatter, "the lock was never taken"),
            LockError::Lost { now } => write!(formatter, "lock lost; the file says {now:?}"),
            LockError::Stale { age } => write!(formatter, "our lock is stale ({age:?})"),
            LockError::Contended => write!(formatter, "the lock changed hands on every attempt"),
            LockError::Io { operation, error } => write!(formatter, "{operation}: {error}"),
        }
    }
}

impl fmt::Display for ViewError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ViewError::JournalMissing { signs } => {
                write!(formatter, "journal missing, though {signs:?} exist")
            }
            ViewError::ReflinkRefused { object, reason, .. } => {
                write!(formatter, "reflink of {object:?} refused: {reason:?}")
            }
            ViewError::NoLabels => write!(formatter, "naming by labels without a label source"),
            ViewError::Lock(error) => write!(formatter, "share lock: {error}"),
            ViewError::Place(error) => write!(formatter, "place: {error}"),
            ViewError::Layout(error) => write!(formatter, "layout: {error}"),
            ViewError::Index(error) => write!(formatter, "index record: {error:?}"),
            ViewError::NotOnThisPlatform => write!(formatter, "no atomic switch on this system"),
            ViewError::Io { operation, error } => write!(formatter, "{operation}: {error}"),
        }
    }
}

impl std::error::Error for LockError {}
impl std::error::Error for ViewError {}

impl From<LockError> for ViewError {
    fn from(error: LockError) -> Self {
        ViewError::Lock(error)
    }
}

impl From<PlaceError> for ViewError {
    fn from(error: PlaceError) -> Self {
        ViewError::Place(error)
    }
}

impl From<LayoutError> for ViewError {
    fn from(error: LayoutError) -> Self {
        ViewError::Layout(error)
    }
}

impl From<DecodeError> for ViewError {
    fn from(error: DecodeError) -> Self {
        ViewError::Index(error)
    }
}
