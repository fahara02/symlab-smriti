//! What can go wrong with a removable volume beyond what any place can: its label and its
//! manifest. Every failure is a typed value.

use std::{fmt, io};

use super::label::LabelProblem;
use super::manifest::ManifestProblem;
use crate::error::PlaceError;
use crate::ids::PlaceId;

/// A failure of a removable volume.
#[derive(Debug)]
#[non_exhaustive]
pub enum VolumeError {
    /// The place under the volume failed.
    Place(PlaceError),
    /// The volume has no label: it is not one of ours, and nothing was written to it.
    NoLabel,
    /// The volume already has a label; a label is written once.
    LabelExists,
    /// The label could not be read.
    LabelUnreadable(LabelProblem),
    /// The label names another volume than the id written on the place.
    LabelDisagrees {
        /// The id in the label.
        label: PlaceId,
        /// The id of the place.
        place: PlaceId,
    },
    /// The manifest could not be read.
    ManifestUnreadable(ManifestProblem),
    /// The volume's own files could not be read or written.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
    /// A rule of this crate's own code broke (for example a poisoned lock). A bug, reported.
    Internal(&'static str),
}

impl VolumeError {
    /// Wraps a system error with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> VolumeError {
        move |error| VolumeError::Io { operation, error }
    }
}

impl From<PlaceError> for VolumeError {
    fn from(error: PlaceError) -> Self {
        VolumeError::Place(error)
    }
}

impl fmt::Display for VolumeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VolumeError::Place(error) => write!(formatter, "place: {error}"),
            VolumeError::Io { operation, error } => write!(formatter, "{operation}: {error}"),
            VolumeError::NoLabel
            | VolumeError::LabelExists
            | VolumeError::LabelUnreadable(_)
            | VolumeError::LabelDisagrees { .. }
            | VolumeError::ManifestUnreadable(_)
            | VolumeError::Internal(_) => write!(formatter, "{self:?}"),
        }
    }
}

impl std::error::Error for VolumeError {}
