//! The create-only recipe at an object store, step for step beside the folder's:
//! spool file created → every byte spooled and hashed → spool fsynced → conditional create
//! (`If-None-Match: *`, never replacing) → `HEAD` confirms the object → read back by a fresh
//! `GET` and compared. The receipt exists only after the last step. The fault hook's steps keep
//! their names: "renamed" is the conditional create, "directory synced" the confirming `HEAD`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use super::S3Place;
use super::request::{Call, status_error};
use crate::digest;
use crate::error::{PlaceError, RemoteFault, SyncTarget};
use crate::fault::PutStep;
use crate::ids::{Sha256Bytes, to_hex};
use crate::key::Key;
use crate::place::{CreatedBy, DirectorySync, ReadBack, Receipt};
use crate::remote::http::Body;

/// Most names tried for a spool file.
const SPOOL_ATTEMPTS_MAX: u32 = 64;
/// The suffix of spool files.
const SPOOL_SUFFIX: &str = ".spool";

/// Creates `key` from `source` by the recipe.
pub fn put_new(place: &S3Place, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError> {
    let (file, spool) = create_spool(place)?;
    crash_point(place, PutStep::TempCreated)?;
    let mut spooled = fill_spool(place, file, &spool, source)?;
    let created = conditional_create(place, key, &mut spooled);
    let Spooled { size, sha256, .. } = spooled;
    let _left_for_sweep = fs::remove_file(&spool);
    let version = created?;
    crash_point(place, PutStep::Renamed)?;
    confirm(place, key, size, version.as_deref())?;
    crash_point(place, PutStep::DirectorySynced)?;
    read_back(place, key, &sha256)?;
    crash_point(place, PutStep::ReadBack)?;
    Ok(Receipt {
        key: key.clone(),
        size,
        sha256,
        created_by: CreatedBy::ConditionalCreate,
        directory_sync: DirectorySync::StoreConfirmed,
        read_back: ReadBack::FromStore,
        sealed_sha256: None,
    })
}

fn crash_point(place: &S3Place, step: PutStep) -> Result<(), PlaceError> {
    if place.setup.faults.crash_after(step) {
        return Err(PlaceError::Crashed { after: step });
    }
    Ok(())
}

fn create_spool(place: &S3Place) -> Result<(File, PathBuf), PlaceError> {
    for _attempt in 0..SPOOL_ATTEMPTS_MAX {
        let number = place.spool_counter.fetch_add(1, Ordering::Relaxed);
        let name = format!("{:016x}-{number:016x}{SPOOL_SUFFIX}", place.setup.instance);
        let path = place.setup.spool.join(name);
        let opened = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path);
        match opened {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(PlaceError::Io {
                    operation: "create spool",
                    error,
                });
            }
        }
    }
    Err(PlaceError::Internal("no free spool name"))
}

/// A spool file written and synced, with its size and SHA-256.
struct Spooled {
    file: File,
    size: u64,
    sha256: Sha256Bytes,
}

/// Copies `source` into the spool, hashing it, and fsyncs the spool.
fn fill_spool(
    place: &S3Place,
    mut file: File,
    spool: &Path,
    source: &mut dyn Read,
) -> Result<Spooled, PlaceError> {
    let buffer_bytes = place.setup.limits.buffer_bytes;
    let (size, sha256) = match digest::copy_hashing(source, &mut file, buffer_bytes) {
        Ok(done) => done,
        Err(error) => {
            drop(file);
            let _left_for_sweep = fs::remove_file(spool);
            return Err(PlaceError::Io {
                operation: "write spool",
                error,
            });
        }
    };
    crash_point(place, PutStep::Written)?;
    let synced = if place.setup.faults.fsync_fails(SyncTarget::File) {
        Err(io::Error::other("injected fsync failure"))
    } else {
        file.sync_all()
    };
    if synced.is_err() {
        drop(file);
        let removed = fs::remove_file(spool).is_ok();
        return Err(PlaceError::FsyncFailed {
            target: SyncTarget::File,
            removed,
        });
    }
    crash_point(place, PutStep::FileSynced)?;
    Ok(Spooled { file, size, sha256 })
}

/// The conditional create. Answers the new version's id, if the bucket keeps versions.
fn conditional_create(
    place: &S3Place,
    key: &Key,
    spooled: &mut Spooled,
) -> Result<Option<String>, PlaceError> {
    let _start = spooled
        .file
        .seek(SeekFrom::Start(0))
        .map_err(PlaceError::io("rewind spool"))?;
    let name = place.object_name(key);
    let call = Call {
        method: "PUT",
        object: Some(&name),
        query: &[],
        headers: vec![("if-none-match".to_owned(), "*".to_owned())],
        body: Body::Stream {
            reader: &mut spooled.file,
            length: spooled.size,
        },
        payload_sha256: to_hex(&spooled.sha256),
    };
    let response = place.client.call(call)?;
    match response.status {
        200 => Ok(response
            .header("x-amz-version-id")
            .filter(|text| *text != "null")
            .map(str::to_owned)),
        412 => Err(PlaceError::Exists {
            key: key.clone(),
            same_bytes: existing_matches(place, key, &spooled.sha256)?,
        }),
        _other => Err(status_error(response)),
    }
}

/// Whether the object already at `key` has the SHA-256 `sha256`.
fn existing_matches(place: &S3Place, key: &Key, sha256: &Sha256Bytes) -> Result<bool, PlaceError> {
    use crate::place::Place;
    let mut reader = place.get(key)?;
    let (_size, existing) = digest::sha256_of(&mut reader, place.setup.limits.buffer_bytes)
        .map_err(PlaceError::io("read existing"))?;
    Ok(existing == *sha256)
}

/// Confirms by `HEAD` that the object is there with the size written. When that fails (or the
/// fault hook says so), the new object is removed again: no receipt was given for it.
fn confirm(place: &S3Place, key: &Key, size: u64, version: Option<&str>) -> Result<(), PlaceError> {
    let seen = if place.setup.faults.fsync_fails(SyncTarget::Directory) {
        Err(PlaceError::Internal("injected confirmation failure"))
    } else {
        place.stat(key)
    };
    match seen {
        Ok((seen_size, _version)) if seen_size == size => Ok(()),
        Ok(_other_size) => Err(PlaceError::Remote(RemoteFault::SizeMismatch)),
        Err(_error) => {
            let removed = delete_version(place, key, version).is_ok();
            Err(PlaceError::FsyncFailed {
                target: SyncTarget::Directory,
                removed,
            })
        }
    }
}

/// Deletes the object at `key`, the given version for good where the bucket keeps versions.
pub fn delete_version(place: &S3Place, key: &Key, version: Option<&str>) -> Result<(), PlaceError> {
    let name = place.object_name(key);
    let query: Vec<(&str, &str)> = version.map(|id| ("versionId", id)).into_iter().collect();
    let response = place
        .client
        .call(Call::bare("DELETE", Some(&name), &query))?;
    match response.status {
        200 | 204 => Ok(()),
        _other => Err(status_error(response)),
    }
}

fn read_back(place: &S3Place, key: &Key, sha256: &Sha256Bytes) -> Result<(), PlaceError> {
    use crate::place::Place;
    let mut reader = place.get(key)?;
    let (_size, read) = digest::sha256_of(&mut reader, place.setup.limits.buffer_bytes)
        .map_err(PlaceError::io("read back"))?;
    if read != *sha256 {
        return Err(PlaceError::ReadBackMismatch(key.clone()));
    }
    Ok(())
}

/// Removes every spool file of the spool folder.
pub fn sweep_spool(place: &S3Place) -> Result<u64, PlaceError> {
    let mut removed: u64 = 0;
    let entries = fs::read_dir(&place.setup.spool).map_err(PlaceError::io("read spool"))?;
    for entry in entries {
        let path = entry.map_err(PlaceError::io("read spool entry"))?.path();
        let is_spool = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(SPOOL_SUFFIX));
        if is_spool {
            fs::remove_file(&path).map_err(PlaceError::io("remove spool"))?;
            removed = removed.saturating_add(1);
        }
    }
    Ok(removed)
}
