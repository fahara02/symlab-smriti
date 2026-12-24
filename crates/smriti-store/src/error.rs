//! What can go wrong at a place. Every failure is a typed value; nothing panics.

use std::{fmt, io};

use crate::fault::PutStep;
use crate::key::{Key, KeyProblem};

/// Which fsync failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncTarget {
    /// The new file's own data.
    File,
    /// The folder that names the new file.
    Directory,
}

/// A request the place understood and refused by its rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The key is held at this place: it cannot be removed while the hold lasts.
    Held,
    /// The removal came at or after its deadline: removal happens only before a hold's end.
    DeadlinePassed,
    /// The table of holds is full; nothing grows past its bound.
    HoldsFull,
    /// The ticket was made by another place.
    ForeignTicket,
}

/// Why a clone was refused. A refused clone never falls back to copying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneRefusal {
    /// The file system cannot share extents (`EOPNOTSUPP`, `ENOTTY`).
    NotSupported,
    /// Source and destination are on different file systems (`EXDEV`).
    CrossDevice,
    /// The file system refused the request as invalid (`EINVAL`), for example alignment.
    Invalid,
    /// Something already lies at the destination.
    DestinationExists,
    /// The destination is inside the place itself: a view never lives in the store.
    DestinationInsidePlace,
    /// The destination's folder does not exist.
    NoDestinationFolder,
    /// This operating system has no reflink call this crate uses.
    NotOnThisPlatform,
    /// This kind of place cannot clone at all.
    NotByThisPlace,
    /// Another error from the system; its code is in the error.
    Other,
}

/// A failure at a place.
#[derive(Debug)]
pub enum PlaceError {
    /// The text given as a key is not one.
    InvalidKey(KeyProblem),
    /// No file at this key.
    NotFound(Key),
    /// A file already exists at this key; it was not replaced. `same_bytes` says whether its
    /// SHA-256 equals that of the bytes offered.
    Exists {
        /// The key.
        key: Key,
        /// Whether the existing file has the offered bytes.
        same_bytes: bool,
    },
    /// An fsync failed: the content is unknown and must be written again from its source. The
    /// temporary file, or the new file if the directory sync failed, was removed if `removed`.
    FsyncFailed {
        /// Which fsync failed.
        target: SyncTarget,
        /// Whether what was written was removed again.
        removed: bool,
    },
    /// The bytes read back after writing differ from the bytes written.
    ReadBackMismatch(Key),
    /// The place refused by its rules.
    Refused(Refusal),
    /// The clone was refused; nothing was copied and nothing is left at the destination.
    CloneRefused {
        /// The reason.
        reason: CloneRefusal,
        /// The system's error code, when there was one.
        os_code: Option<i32>,
    },
    /// A folder holds more entries than the configured bound.
    DirectoryTooLarge {
        /// The bound.
        entries_max: u32,
    },
    /// The injected fault hook stopped the write after this step, as a crash would.
    Crashed {
        /// The last step done.
        after: PutStep,
    },
    /// The folder is not a place: its id file is missing or unreadable.
    NotAPlace,
    /// An input or output error from the system.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
    /// A rule of this crate's own code broke (for example a poisoned lock). A bug, reported.
    Internal(&'static str),
}

impl PlaceError {
    /// Wraps a system error with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> PlaceError {
        move |error| PlaceError::Io { operation, error }
    }
}

impl From<KeyProblem> for PlaceError {
    fn from(problem: KeyProblem) -> Self {
        PlaceError::InvalidKey(problem)
    }
}

impl fmt::Display for PlaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let PlaceError::Io { operation, error } = self {
            return write!(formatter, "{operation}: {error}");
        }
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for PlaceError {}
