//! What can go wrong while laying out or reading objects. Typed; nothing panics.

use std::{fmt, io};

use smriti_store::{Key, PlaceError};

use crate::native::manifest::ManifestProblem;
use crate::object_id::ObjectId;

/// A failure of a layout.
#[derive(Debug)]
#[non_exhaustive]
pub enum LayoutError {
    /// The place failed.
    Place(PlaceError),
    /// A file already exists at this key with other bytes; nothing was replaced.
    Mismatch(Key),
    /// The bytes written hash to another identity than the manifest says. The object folder is
    /// left unfinished (no sidecar), and is reported as such.
    IdentityMismatch {
        /// What the manifest said.
        expected: ObjectId,
        /// What the bytes hash to.
        written: ObjectId,
    },
    /// The bytes written have another size than the manifest says.
    SizeMismatch {
        /// What the manifest said.
        expected: u64,
        /// What was written.
        written: u64,
    },
    /// A manifest is not in the canonical form.
    Manifest(ManifestProblem),
    /// A manifest's sidecar does not match its manifest.
    SidecarMismatch(Key),
    /// A folder holds more entries than the configured bound.
    FolderTooLarge {
        /// The bound.
        entries_max: u32,
    },
    /// An input or output error.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
}

impl LayoutError {
    /// Wraps a system error with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> LayoutError {
        move |error| LayoutError::Io { operation, error }
    }
}

impl From<PlaceError> for LayoutError {
    fn from(error: PlaceError) -> Self {
        LayoutError::Place(error)
    }
}

impl From<ManifestProblem> for LayoutError {
    fn from(problem: ManifestProblem) -> Self {
        LayoutError::Manifest(problem)
    }
}

impl fmt::Display for LayoutError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let LayoutError::Io { operation, error } = self {
            return write!(formatter, "{operation}: {error}");
        }
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for LayoutError {}
