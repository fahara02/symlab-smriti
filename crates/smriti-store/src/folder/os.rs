//! The few system calls the folder place needs beyond `std`, one function each, with the Linux
//! version through rustix's safe wrappers and a plain fallback elsewhere.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use crate::error::CloneRefusal;
use crate::place::{CreatedBy, DirectorySync};

/// Gives `from` the name `to` without ever replacing a file at `to`. Fails with
/// `io::ErrorKind::AlreadyExists` if `to` exists.
pub fn rename_no_replace(from: &Path, to: &Path) -> io::Result<CreatedBy> {
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(CreatedBy::RenameNoReplace),
            // The file system or kernel has no RENAME_NOREPLACE: link, then unlink.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
            Err(errno) => return Err(io::Error::from(errno)),
        }
    }
    link_then_unlink(from, to)
}

/// Creates `to` as a second name of `from` (never replacing), then removes `from`. If the
/// removal fails, the temporary name is left for the sweep: the file is already in place.
pub fn link_then_unlink(from: &Path, to: &Path) -> io::Result<CreatedBy> {
    fs::hard_link(from, to)?;
    let _left_for_sweep = fs::remove_file(from);
    Ok(CreatedBy::LinkThenUnlink)
}

/// Fsyncs the folder at `path`, where the platform allows it.
pub fn sync_directory(path: &Path) -> io::Result<DirectorySync> {
    #[cfg(unix)]
    {
        File::open(path)?.sync_all()?;
        Ok(DirectorySync::Synced)
    }
    #[cfg(not(unix))]
    {
        let _unused = path;
        Ok(DirectorySync::NotOnThisPlatform)
    }
}

/// Advises the system to drop the cached pages of `file`. True if the advice was taken.
pub fn advise_cache_drop(file: &File) -> bool {
    #[cfg(target_os = "linux")]
    {
        rustix::fs::fadvise(file, 0, None, rustix::fs::Advice::DontNeed).is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _unused = file;
        false
    }
}

/// Makes `destination` share the extents of `source` (FICLONE). Never copies.
pub fn reflink(destination: &File, source: &File) -> Result<(), (CloneRefusal, Option<i32>)> {
    #[cfg(target_os = "linux")]
    {
        use rustix::io::Errno;
        rustix::fs::ioctl_ficlone(destination, source).map_err(|errno| {
            let reason = match errno {
                Errno::OPNOTSUPP | Errno::NOTTY => CloneRefusal::NotSupported,
                Errno::XDEV => CloneRefusal::CrossDevice,
                Errno::INVAL => CloneRefusal::Invalid,
                _ => CloneRefusal::Other,
            };
            (reason, Some(errno.raw_os_error()))
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _unused = (destination, source);
        Err((CloneRefusal::NotOnThisPlatform, None))
    }
}

/// Whether this platform has a folder fsync this crate can call.
pub const fn directory_sync_possible() -> bool {
    cfg!(unix)
}
