//! The create-only write recipe of a folder place: temporary file → fsync → no-replace rename (or
//! link, then unlink) → folder fsync → read back and compare. The receipt exists only after the
//! last step. An fsync error makes the content unknown: what was written is removed and the
//! caller writes again from its source, never trusting a retried fsync.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::{FolderPlace, os};
use crate::digest;
use crate::error::{PlaceError, SyncTarget};
use crate::fault::PutStep;
use crate::ids::Sha256Bytes;
use crate::key::Key;
use crate::place::{CreatedBy, DirectorySync, ReadBack, Receipt};

/// Creates `key` from `source` by the recipe.
pub fn put_new(
    place: &FolderPlace,
    key: &Key,
    source: &mut dyn Read,
) -> Result<Receipt, PlaceError> {
    let folder = make_folders(place, key)?;
    let final_path = place.key_path(key);
    let (file, temp_path) = create_temp(place)?;
    let (size, sha256) = write_temp(place, file, &temp_path, source)?;
    let pending = Pending {
        key,
        temp_path: &temp_path,
        final_path: &final_path,
        sha256,
    };
    let created_by = give_final_name(place, &pending)?;
    let directory_sync = sync_new_entry(place, &folder, &final_path)?;
    let read_back = read_back(place, &pending)?;
    Ok(Receipt {
        key: key.clone(),
        size,
        sha256,
        created_by,
        directory_sync,
        read_back,
        sealed_sha256: None,
    })
}

/// A written, synced temporary file on its way to its final name.
struct Pending<'a> {
    key: &'a Key,
    temp_path: &'a Path,
    final_path: &'a Path,
    sha256: Sha256Bytes,
}

/// Stops here, as a crash would, if the fault hook says so.
fn crash_point(place: &FolderPlace, step: PutStep) -> Result<(), PlaceError> {
    if place.setup.faults.crash_after(step) {
        return Err(PlaceError::Crashed { after: step });
    }
    Ok(())
}

/// Makes the missing folders of `key`, one at a time, fsyncing the parent of each new one so
/// that its name is durable too. Returns the folder that will name the file.
fn make_folders(place: &FolderPlace, key: &Key) -> Result<PathBuf, PlaceError> {
    let components: Vec<&str> = key.components().collect();
    let parents = components
        .split_last()
        .map_or(&[][..], |(_name, parents)| parents);
    let mut folder = place.root.clone();
    for name in parents {
        let parent = folder.clone();
        folder.push(name);
        match fs::create_dir(&folder) {
            Ok(()) => {
                let _synced = os::sync_directory(&parent).map_err(PlaceError::io("sync parent"))?;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(PlaceError::Io {
                    operation: "create folder",
                    error,
                });
            }
        }
    }
    Ok(folder)
}

/// Most names tried for a temporary file. A name is taken only if an earlier run with the
/// same instance number left a file behind.
const TEMP_ATTEMPTS_MAX: u32 = 64;

/// Creates a new, empty temporary file under a name no other file has.
fn create_temp(place: &FolderPlace) -> Result<(File, PathBuf), PlaceError> {
    for _attempt in 0..TEMP_ATTEMPTS_MAX {
        let path = place.temp_path();
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(PlaceError::Io {
                    operation: "create temp",
                    error,
                });
            }
        }
    }
    Err(PlaceError::Internal("no free temporary name"))
}

/// Writes every byte to the new temporary file and fsyncs it.
fn write_temp(
    place: &FolderPlace,
    mut file: File,
    temp_path: &Path,
    source: &mut dyn Read,
) -> Result<(u64, Sha256Bytes), PlaceError> {
    crash_point(place, PutStep::TempCreated)?;
    let buffer_bytes = place.setup.limits.buffer_bytes;
    let copied = digest::copy_hashing(source, &mut file, buffer_bytes);
    let (size, sha256) = match copied {
        Ok(done) => done,
        Err(error) => {
            drop(file);
            let _left_for_sweep = fs::remove_file(temp_path);
            return Err(PlaceError::Io {
                operation: "write temp",
                error,
            });
        }
    };
    crash_point(place, PutStep::Written)?;
    if sync_file(place, &file).is_err() {
        drop(file);
        let removed = fs::remove_file(temp_path).is_ok();
        return Err(PlaceError::FsyncFailed {
            target: SyncTarget::File,
            removed,
        });
    }
    crash_point(place, PutStep::FileSynced)?;
    Ok((size, sha256))
}

fn sync_file(place: &FolderPlace, file: &File) -> io::Result<()> {
    if place.setup.faults.fsync_fails(SyncTarget::File) {
        return Err(io::Error::other("injected fsync failure"));
    }
    file.sync_all()
}

/// Gives the temporary file its final name, never replacing a file already there.
fn give_final_name(place: &FolderPlace, pending: &Pending<'_>) -> Result<CreatedBy, PlaceError> {
    let temp_path = pending.temp_path;
    match os::rename_no_replace(temp_path, pending.final_path) {
        Ok(created_by) => {
            crash_point(place, PutStep::Renamed)?;
            Ok(created_by)
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let _left_for_sweep = fs::remove_file(temp_path);
            let same_bytes = existing_matches(place, pending.final_path, &pending.sha256)?;
            Err(PlaceError::Exists {
                key: pending.key.clone(),
                same_bytes,
            })
        }
        Err(error) => {
            let _left_for_sweep = fs::remove_file(temp_path);
            Err(PlaceError::Io {
                operation: "rename",
                error,
            })
        }
    }
}

/// Whether the file already at `path` has the SHA-256 `sha256`.
fn existing_matches(
    place: &FolderPlace,
    path: &Path,
    sha256: &Sha256Bytes,
) -> Result<bool, PlaceError> {
    let mut file = File::open(path).map_err(PlaceError::io("open existing"))?;
    let buffer_bytes = place.setup.limits.buffer_bytes;
    let (_size, existing) =
        digest::sha256_of(&mut file, buffer_bytes).map_err(PlaceError::io("read existing"))?;
    Ok(existing == *sha256)
}

/// Fsyncs the folder that now names the file. If that fails, the new file is removed again:
/// its name may not be durable, and no receipt was given for it.
fn sync_new_entry(
    place: &FolderPlace,
    folder: &Path,
    final_path: &Path,
) -> Result<DirectorySync, PlaceError> {
    let synced = if place.setup.faults.fsync_fails(SyncTarget::Directory) {
        Err(io::Error::other("injected fsync failure"))
    } else {
        os::sync_directory(folder)
    };
    match synced {
        Ok(directory_sync) => {
            crash_point(place, PutStep::DirectorySynced)?;
            // The temporary name is gone; making that durable only saves a later sweep.
            let _temp_folder = os::sync_directory(&place.temp_folder());
            Ok(directory_sync)
        }
        Err(_error) => {
            let removed = fs::remove_file(final_path).is_ok();
            Err(PlaceError::FsyncFailed {
                target: SyncTarget::Directory,
                removed,
            })
        }
    }
}

/// Reads the file back by its final name, after advising the system to drop its cached pages,
/// and compares the hash with the one computed while writing.
fn read_back(place: &FolderPlace, pending: &Pending<'_>) -> Result<ReadBack, PlaceError> {
    let mut file = File::open(pending.final_path).map_err(PlaceError::io("open for read-back"))?;
    let kind = if os::advise_cache_drop(&file) {
        ReadBack::AfterCacheDropAdvice
    } else {
        ReadBack::PageCache
    };
    let buffer_bytes = place.setup.limits.buffer_bytes;
    let (_size, read) =
        digest::sha256_of(&mut file, buffer_bytes).map_err(PlaceError::io("read back"))?;
    if read != pending.sha256 {
        return Err(PlaceError::ReadBackMismatch(pending.key.clone()));
    }
    crash_point(place, PutStep::ReadBack)?;
    Ok(kind)
}
