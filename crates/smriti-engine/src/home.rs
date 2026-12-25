//! The engine's own folder: the run counter, which gives every run a new epoch (wish ids of an
//! earlier run are refused, and holds of an earlier run are unknown), and the index file. Files
//! here are replaced whole: written beside, flushed, renamed.

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use smriti_core::Epoch;

use crate::error::EngineError;

/// The run counter's file.
const EPOCH_FILE: &str = "epoch";
/// The index file.
pub const INDEX_FILE: &str = "index";
/// The suffix of a file being written.
const NEW_SUFFIX: &str = ".new";

/// Takes the next run number: one more than the last, kept durably before the run starts.
pub fn next_epoch(home: &Path) -> Result<Epoch, EngineError> {
    fs::create_dir_all(home).map_err(EngineError::home("create home"))?;
    let path = home.join(EPOCH_FILE);
    let last = match fs::read_to_string(&path) {
        Ok(text) => text.trim().parse::<u32>().unwrap_or(0),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => return Err(EngineError::home("read epoch")(error)),
    };
    let next = last.checked_add(1).ok_or(EngineError::Home {
        operation: "count runs",
        error: std::io::Error::other("run counter at its end"),
    })?;
    replace_file(&path, &mut |out| writeln!(out, "{next}"))?;
    Ok(Epoch(next))
}

/// Writes the file at `path` whole with `fill`, then puts it in place by a rename, so a reader
/// finds the old file or the new one, never a part.
pub fn replace_file(
    path: &Path,
    fill: &mut dyn FnMut(&mut dyn Write) -> std::io::Result<()>,
) -> Result<(), EngineError> {
    let mut new_name = path.as_os_str().to_owned();
    new_name.push(NEW_SUFFIX);
    let new_path = PathBuf::from(new_name);
    let file = File::create(&new_path).map_err(EngineError::home("create file"))?;
    let mut out = BufWriter::new(file);
    fill(&mut out).map_err(EngineError::home("write file"))?;
    let file = out
        .into_inner()
        .map_err(|error| EngineError::home("flush file")(error.into_error()))?;
    file.sync_all().map_err(EngineError::home("sync file"))?;
    fs::rename(&new_path, path).map_err(EngineError::home("rename file"))?;
    if let Some(folder) = path.parent() {
        // A folder cannot be opened for a flush on every system; the rename stands either way.
        let _synced = File::open(folder).and_then(|handle| handle.sync_all());
    }
    Ok(())
}
