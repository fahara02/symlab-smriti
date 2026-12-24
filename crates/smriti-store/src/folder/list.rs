//! Listing a folder place without recursion and with bounded memory: one sorted folder per level
//! of the walk, each at most `entries_per_folder_max` names, at most `COMPONENTS_MAX` levels.

use std::fs;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::vec::IntoIter;

use super::FolderPlace;
use crate::error::PlaceError;
use crate::key::{COMPONENTS_MAX, Key, Prefix, check_component};
use crate::place::{ListEnd, Listed};

/// One entry of a folder: its name, and whether it is a folder.
type Entry = (String, bool);

/// One level of the walk: the folder's path, the key text that leads to it, and the entries
/// still to visit.
struct Level {
    path: PathBuf,
    key_prefix: String,
    entries: IntoIter<Entry>,
}

/// Visits every key under `prefix` in component-wise byte order.
pub fn list(
    place: &FolderPlace,
    prefix: &Prefix,
    visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
) -> Result<ListEnd, PlaceError> {
    let mut path = place.root.clone();
    path.extend(prefix.components());
    if !path.is_dir() {
        return Ok(ListEnd::Complete { count: 0 });
    }
    let key_prefix: String = prefix.components().map(|part| format!("{part}/")).collect();
    let mut walk = Walk::start(path, key_prefix, place.setup.limits.entries_per_folder_max)?;
    let mut count: u64 = 0;
    while let Some(listed) = walk.next_file()? {
        count = count.saturating_add(1);
        if visit(listed).is_break() {
            return Ok(ListEnd::Stopped { count });
        }
    }
    Ok(ListEnd::Complete { count })
}

/// A depth-first walk with an explicit stack instead of recursion.
struct Walk {
    stack: Vec<Level>,
    entries_max: u32,
}

impl Walk {
    fn start(path: PathBuf, key_prefix: String, entries_max: u32) -> Result<Walk, PlaceError> {
        let entries = read_sorted(&path, entries_max)?.into_iter();
        let stack = vec![Level {
            path,
            key_prefix,
            entries,
        }];
        Ok(Walk { stack, entries_max })
    }

    /// The next file of the walk, entering folders on the way; `None` at the end.
    fn next_file(&mut self) -> Result<Option<Listed>, PlaceError> {
        while let Some(top) = self.stack.last_mut() {
            let Some((name, is_folder)) = top.entries.next() else {
                let _done = self.stack.pop();
                continue;
            };
            let key_text = format!("{}{name}", top.key_prefix);
            let path = top.path.join(&name);
            if is_folder {
                self.enter(path, key_text)?;
                continue;
            }
            let Ok(key) = Key::new(&key_text) else {
                continue;
            };
            let size = fs::symlink_metadata(&path)
                .map_err(PlaceError::io("stat"))?
                .len();
            return Ok(Some(Listed { key, size }));
        }
        Ok(None)
    }

    /// Enters a folder, unless it lies deeper than any key can.
    fn enter(&mut self, path: PathBuf, key_text: String) -> Result<(), PlaceError> {
        if self.stack.len() >= COMPONENTS_MAX {
            return Ok(());
        }
        let entries = read_sorted(&path, self.entries_max)?.into_iter();
        self.stack.push(Level {
            path,
            key_prefix: format!("{key_text}/"),
            entries,
        });
        Ok(())
    }
}

/// The names in the folder at `path` that can be keys (files and folders, not links, not
/// hidden, valid components), sorted by bytes. Refuses a folder with more than `entries_max`
/// entries of any kind, so memory stays bounded.
fn read_sorted(path: &PathBuf, entries_max: u32) -> Result<Vec<Entry>, PlaceError> {
    let mut kept: Vec<Entry> = Vec::new();
    let mut seen: u32 = 0;
    for entry in fs::read_dir(path).map_err(PlaceError::io("read folder"))? {
        let entry = entry.map_err(PlaceError::io("read folder entry"))?;
        seen = seen.saturating_add(1);
        if seen > entries_max {
            return Err(PlaceError::DirectoryTooLarge { entries_max });
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if check_component(&name).is_err() {
            continue;
        }
        let kind = entry
            .file_type()
            .map_err(PlaceError::io("read entry type"))?;
        if kind.is_dir() || kind.is_file() {
            kept.push((name, kind.is_dir()));
        }
    }
    kept.sort_unstable();
    Ok(kept)
}
