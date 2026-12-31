//! The control log on disk: one append-only text file in a folder the host chooses (the
//! engine's own folder). Records are appended and flushed before a command is answered, so a
//! power cut loses at most a command not yet answered. At opening, a last line torn by a power
//! cut is cut off; a bad line followed by good ones is damage and stops the opening.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use smriti_core::TimeMs;

use crate::config::ControlConfig;
use crate::control::Control;
use crate::error::{ControlError, LogProblem};
use crate::record::{Numbered, decode, encode};

/// The name of the control log in its folder.
pub const CONTROL_LOG: &str = "control.log";

/// What was being done when the log failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogOperation {
    /// Opening or making the file.
    Open,
    /// Reading it.
    Read,
    /// Cutting off a torn last line.
    CutTail,
    /// Appending records.
    Append,
    /// Flushing them.
    Flush,
}

/// Why the control log failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum LogError {
    /// The file system failed.
    Io {
        /// What was being done.
        operation: LogOperation,
        /// The error.
        error: io::Error,
    },
    /// The records do not rebuild a controller.
    Control(ControlError),
}

impl std::fmt::Display for LogError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LogError::Io { operation, error } => write!(formatter, "{operation:?}: {error}"),
            LogError::Control(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for LogError {}

/// Wraps an I/O error with what was being done.
fn failed(operation: LogOperation) -> impl FnOnce(io::Error) -> LogError {
    move |error| LogError::Io { operation, error }
}

/// What the opening found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogOpened {
    /// Records read.
    pub records: u64,
    /// True when a torn last line was cut off.
    pub torn_tail_cut: bool,
}

/// The records of a log's text, and the length of its good part; a bad last line is torn.
fn read_records(text: &str) -> Result<(Vec<Numbered>, usize, bool), LogProblem> {
    let mut records = Vec::new();
    let mut good = 0_usize;
    let mut lines = text.split_inclusive('\n').peekable();
    let mut line_no = 0_u64;
    while let Some(line) = lines.next() {
        line_no = line_no.saturating_add(1);
        let whole = line.ends_with('\n');
        match decode(line.trim_end_matches('\n')) {
            Ok(numbered) if whole => records.push(numbered),
            Ok(_) | Err(_) if lines.peek().is_none() => return Ok((records, good, true)),
            Ok(_) | Err(_) => return Err(LogProblem::Damaged { line: line_no }),
        }
        good = good.saturating_add(line.len());
    }
    Ok((records, good, false))
}

/// The control log file.
pub struct LogFile {
    path: PathBuf,
    file: File,
}

impl LogFile {
    /// Opens (or makes) the log in `folder` and reads its records; a torn last line is cut.
    ///
    /// # Errors
    /// [`LogError::Io`], or [`LogError::Control`] when a line before the last is damaged.
    pub fn open(folder: &Path) -> Result<(LogFile, Vec<Numbered>, LogOpened), LogError> {
        fs::create_dir_all(folder).map_err(failed(LogOperation::Open))?;
        let path = folder.join(CONTROL_LOG);
        if !path.exists() {
            let _made = File::create(&path).map_err(failed(LogOperation::Open))?;
        }
        let bytes = fs::read(&path).map_err(failed(LogOperation::Read))?;
        let text = String::from_utf8_lossy(&bytes);
        let (records, good, torn) =
            read_records(&text).map_err(|problem| LogError::Control(ControlError::Log(problem)))?;
        if torn {
            // Cut through a handle of its own with write access: a handle opened to append
            // may not change the length (Windows refuses it).
            let length = u64::try_from(good).unwrap_or(u64::MAX);
            let cutter = OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(failed(LogOperation::CutTail))?;
            cutter
                .set_len(length)
                .map_err(failed(LogOperation::CutTail))?;
            cutter.sync_all().map_err(failed(LogOperation::CutTail))?;
        }
        let file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(&path)
            .map_err(failed(LogOperation::Open))?;
        let opened = LogOpened {
            records: u64::try_from(records.len()).unwrap_or(u64::MAX),
            torn_tail_cut: torn,
        };
        Ok((LogFile { path, file }, records, opened))
    }

    /// The path of the file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends records and flushes them to the disk.
    ///
    /// # Errors
    /// [`LogError::Io`].
    pub fn append(&mut self, records: &[Numbered]) -> Result<(), LogError> {
        if records.is_empty() {
            return Ok(());
        }
        let text: String = records.iter().map(encode).collect();
        self.file
            .write_all(text.as_bytes())
            .map_err(failed(LogOperation::Append))?;
        self.file.sync_data().map_err(failed(LogOperation::Flush))
    }
}

/// A controller and its log: every command's records are on disk before it is answered.
pub struct Persisted {
    control: Control,
    log: LogFile,
}

impl Persisted {
    /// Opens the log in `folder` and rebuilds the controller from it at `now`.
    ///
    /// # Errors
    /// [`LogError`] when the log cannot be read or does not rebuild a controller.
    pub fn open(
        folder: &Path,
        config: ControlConfig,
        now: TimeMs,
    ) -> Result<(Persisted, LogOpened), LogError> {
        let (log, records, opened) = LogFile::open(folder)?;
        let control = Control::restore(config, now, &records).map_err(LogError::Control)?;
        let mut persisted = Persisted { control, log };
        persisted.flush()?;
        Ok((persisted, opened))
    }

    /// Runs a command on the controller and writes its records before returning its answer.
    ///
    /// # Errors
    /// [`LogError::Io`] when the records could not be written; the command took effect in
    /// memory, and is lost at the next opening.
    pub fn apply<T>(&mut self, command: impl FnOnce(&mut Control) -> T) -> Result<T, LogError> {
        let answer = command(&mut self.control);
        self.flush()?;
        Ok(answer)
    }

    /// Writes the records made so far.
    fn flush(&mut self) -> Result<(), LogError> {
        let records = self.control.take_records();
        self.log.append(&records)
    }

    /// The controller, to read.
    #[must_use]
    pub fn control(&self) -> &Control {
        &self.control
    }
}
