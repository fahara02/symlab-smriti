//! The space of a place: total, free and available bytes, read by a probe. A folder place
//! reads its file system (statvfs on unix, GetDiskFreeSpaceExW on windows, through `fs4`);
//! any other place (an object store, a removable volume) brings its own probe.

use std::fs;
use std::io;
use std::path::PathBuf;

/// The space of a place at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Space {
    /// Bytes in all.
    pub total: u64,
    /// Bytes not used.
    pub free: u64,
    /// Bytes the archive may still write: free less what the file system keeps back.
    pub available: u64,
}

impl Space {
    /// Bytes used: total less free.
    #[must_use]
    pub const fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// Checks the numbers fit together: available within free, free within total.
    ///
    /// # Errors
    /// [`SpaceError::Inconsistent`].
    pub fn check(self) -> Result<Space, SpaceError> {
        if self.available <= self.free && self.free <= self.total {
            Ok(self)
        } else {
            Err(SpaceError::Inconsistent)
        }
    }
}

/// Why the space of a place could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SpaceError {
    /// The place's folder is not there.
    NotFound,
    /// The place refused to tell.
    Denied,
    /// The place cannot tell its space.
    Unsupported,
    /// The place is not reachable now.
    Away,
    /// The place answered with numbers that do not fit together.
    Inconsistent,
    /// Any other failure of the file system or the link.
    Failed,
}

/// The I/O failures with an error of their own; any other is [`SpaceError::Failed`].
const IO_KINDS: [(io::ErrorKind, SpaceError); 8] = [
    (io::ErrorKind::NotFound, SpaceError::NotFound),
    (io::ErrorKind::PermissionDenied, SpaceError::Denied),
    (io::ErrorKind::Unsupported, SpaceError::Unsupported),
    (io::ErrorKind::TimedOut, SpaceError::Away),
    (io::ErrorKind::NotConnected, SpaceError::Away),
    (io::ErrorKind::ConnectionRefused, SpaceError::Away),
    (io::ErrorKind::ConnectionReset, SpaceError::Away),
    (io::ErrorKind::ConnectionAborted, SpaceError::Away),
];

impl SpaceError {
    /// The error of an I/O failure.
    #[must_use]
    pub fn of_io(error: &io::Error) -> SpaceError {
        let kind = error.kind();
        IO_KINDS
            .iter()
            .find(|(each, _)| *each == kind)
            .map_or(SpaceError::Failed, |(_, mapped)| *mapped)
    }

    /// The short name used in reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            SpaceError::NotFound => "not-found",
            SpaceError::Denied => "denied",
            SpaceError::Unsupported => "unsupported",
            SpaceError::Away => "away",
            SpaceError::Inconsistent => "inconsistent",
            SpaceError::Failed => "failed",
        }
    }
}

/// Something that can tell the space of a place.
pub trait SpaceProbe {
    /// The space now.
    ///
    /// # Errors
    /// Why it could not be read.
    fn space(&self) -> Result<Space, SpaceError>;
}

/// The space of the file system that holds a folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderSpace {
    folder: PathBuf,
}

impl FolderSpace {
    /// A probe of the file system holding `folder`.
    #[must_use]
    pub fn new(folder: impl Into<PathBuf>) -> FolderSpace {
        FolderSpace {
            folder: folder.into(),
        }
    }
}

impl SpaceProbe for FolderSpace {
    fn space(&self) -> Result<Space, SpaceError> {
        // A folder that is not there has no space of its own: Windows would answer for its
        // drive, so the folder is looked at first, on every system alike.
        let _folder = fs::metadata(&self.folder).map_err(|error| SpaceError::of_io(&error))?;
        let stats = fs4::statvfs(&self.folder).map_err(|error| SpaceError::of_io(&error))?;
        Space {
            total: stats.total_space(),
            free: stats.free_space(),
            available: stats.available_space(),
        }
        .check()
    }
}
