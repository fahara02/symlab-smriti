//! Trees and the atomic switch. A view's folder holds `current`, a symbolic link to one tree
//! under `.trees/<generation>`. A rebuild fills a new tree, confirms the share lock, makes a
//! new link beside `current` and renames it over `current`: a reader sees the old tree or the
//! new one, never a part. Trees no link names (left by a crash mid-build) are removed before a
//! build; the tree replaced is removed after the switch.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::ViewError;
use crate::lock::ShareLock;

/// The link people open.
pub const CURRENT_LINK: &str = "current";
/// The folder of the trees.
pub const TREES_FOLDER: &str = ".trees";
/// The new link, made beside `current` before the rename.
const NEXT_LINK: &str = ".current.next";
/// Digits of a generation's folder name.
const GENERATION_DIGITS: usize = 20;

/// The generation `current` names, if a view was ever switched in.
pub fn current_generation(root: &Path) -> Result<Option<u64>, ViewError> {
    match fs::read_link(root.join(CURRENT_LINK)) {
        Ok(target) => Ok(target
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.parse::<u64>().ok())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(ViewError::io("read current view")(error)),
    }
}

/// The folder of generation `generation`.
pub fn tree_path(root: &Path, generation: u64) -> PathBuf {
    root.join(TREES_FOLDER)
        .join(format!("{generation:0GENERATION_DIGITS$}"))
}

/// Removes every tree but the current one, and returns the next generation's empty folder.
pub fn fresh_tree(root: &Path, current: Option<u64>) -> Result<(u64, PathBuf), ViewError> {
    let trees = root.join(TREES_FOLDER);
    fs::create_dir_all(&trees).map_err(ViewError::io("create trees folder"))?;
    let mut highest = current.unwrap_or(0);
    let listing = fs::read_dir(&trees).map_err(ViewError::io("list trees"))?;
    for entry in listing {
        let entry = entry.map_err(ViewError::io("list trees"))?;
        let generation = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u64>().ok());
        highest = highest.max(generation.unwrap_or(0));
        if generation.is_none_or(|found| Some(found) != current) {
            remove_tree(&entry.path())?;
        }
    }
    let next = highest.saturating_add(1);
    let path = tree_path(root, next);
    fs::create_dir(&path).map_err(ViewError::io("create tree"))?;
    Ok((next, path))
}

/// Removes a tree (or a stray file among the trees).
pub fn remove_tree(path: &Path) -> Result<(), ViewError> {
    let is_folder = fs::symlink_metadata(path).is_ok_and(|found| found.is_dir());
    let removed = if is_folder {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    };
    match removed {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(ViewError::io("remove tree")(error)),
    }
}

/// Switches `current` to `generation`, after the lock is confirmed ours and fresh.
pub fn switch_to(root: &Path, generation: u64, lock: &mut ShareLock) -> Result<(), ViewError> {
    lock.confirm()?;
    let target = Path::new(TREES_FOLDER).join(format!("{generation:0GENERATION_DIGITS$}"));
    let next = root.join(NEXT_LINK);
    remove_tree(&next)?;
    make_link(&target, &next)?;
    fs::rename(&next, root.join(CURRENT_LINK)).map_err(ViewError::io("switch view"))?;
    // A folder cannot be opened for a flush on every system; the rename stands either way.
    let _synced = fs::File::open(root).and_then(|folder| folder.sync_all());
    Ok(())
}

#[cfg(unix)]
fn make_link(target: &Path, link: &Path) -> Result<(), ViewError> {
    std::os::unix::fs::symlink(target, link).map_err(ViewError::io("make view link"))
}

#[cfg(not(unix))]
fn make_link(_target: &Path, _link: &Path) -> Result<(), ViewError> {
    Err(ViewError::NotOnThisPlatform)
}
