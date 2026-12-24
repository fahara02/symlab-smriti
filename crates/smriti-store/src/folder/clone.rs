//! Cloning by reflink into a view outside the place. A refused clone leaves nothing behind and
//! never falls back to copying; `copy_file_range` is never used, because over a network mount
//! it silently makes a full copy on the far side.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::Path;

use super::{FolderPlace, os};
use crate::error::{CloneRefusal, PlaceError};
use crate::key::Key;
use crate::place::Cloned;

/// Makes `destination` a reflink of `key`.
pub fn clone_to(place: &FolderPlace, key: &Key, destination: &Path) -> Result<Cloned, PlaceError> {
    let size = place.file_size(key)?;
    let source = File::open(place.key_path(key)).map_err(PlaceError::io("open source"))?;
    check_destination(place, destination)?;
    let target = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(refused(CloneRefusal::DestinationExists, None));
        }
        Err(error) => {
            return Err(PlaceError::Io {
                operation: "create clone",
                error,
            });
        }
    };
    if let Err((reason, os_code)) = os::reflink(&target, &source) {
        drop(target);
        fs::remove_file(destination).map_err(PlaceError::io("remove refused clone"))?;
        return Err(refused(reason, os_code));
    }
    target.sync_all().map_err(PlaceError::io("sync clone"))?;
    if let Some(folder) = destination.parent() {
        let _synced = os::sync_directory(folder).map_err(PlaceError::io("sync view folder"))?;
    }
    Ok(Cloned { size })
}

/// A view lives outside the place, in a folder that exists.
fn check_destination(place: &FolderPlace, destination: &Path) -> Result<(), PlaceError> {
    let Some(folder) = destination.parent() else {
        return Err(refused(CloneRefusal::NoDestinationFolder, None));
    };
    let Ok(folder) = fs::canonicalize(folder) else {
        return Err(refused(CloneRefusal::NoDestinationFolder, None));
    };
    let root = fs::canonicalize(&place.root).map_err(PlaceError::io("resolve root"))?;
    if folder.starts_with(&root) {
        return Err(refused(CloneRefusal::DestinationInsidePlace, None));
    }
    Ok(())
}

fn refused(reason: CloneRefusal, os_code: Option<i32>) -> PlaceError {
    PlaceError::CloneRefused { reason, os_code }
}
