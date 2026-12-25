//! What the program says: lines on standard output, errors on standard error, JSON for scripts,
//! and the exit codes. A closed output (a pipe whose reader left) is not an error of the work.

use std::fmt;
use std::io::{self, Write};

use smriti_engine::EngineError;

/// The work was done.
pub const EXIT_OK: u8 = 0;
/// The work could not be done: configuration, files or places.
pub const EXIT_FAILED: u8 = 1;
/// The command line was wrong.
pub const EXIT_USAGE: u8 = 2;
/// A removal was not carried out: the proof rule refused it for now.
pub const EXIT_REFUSED: u8 = 3;
/// The work was done and found problems: damaged or missing copies, or too few copies.
pub const EXIT_PROBLEMS: u8 = 4;
/// The rebuilt index differs from the live index file, or there is no live file.
pub const EXIT_DIFFERS: u8 = 5;

/// Why a command stopped, with the exit code to stop with.
#[derive(Debug)]
pub struct CliError {
    /// The exit code.
    pub code: u8,
    /// One plain line for a person.
    pub message: String,
}

impl CliError {
    /// The work could not be done.
    pub fn failed(message: impl Into<String>) -> CliError {
        CliError {
            code: EXIT_FAILED,
            message: message.into(),
        }
    }

    /// The command line was wrong.
    pub fn usage(message: impl Into<String>) -> CliError {
        CliError {
            code: EXIT_USAGE,
            message: message.into(),
        }
    }

    /// Wraps an engine error with what was being done.
    pub fn engine(doing: &'static str) -> impl FnOnce(EngineError) -> CliError {
        move |error| CliError::failed(format!("{doing}: {error}"))
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Writes one line on standard output.
pub fn line(text: &str) {
    let mut out = io::stdout().lock();
    let _written = writeln!(out, "{text}");
    let _flushed = out.flush();
}

/// Writes one line on standard error, after the program's name.
pub fn complain(text: &str) {
    let mut out = io::stderr().lock();
    let _written = writeln!(out, "smriti: {text}");
}

/// Writes `value` as indented JSON on standard output.
pub fn json(value: &serde_json::Value) {
    match serde_json::to_string_pretty(value) {
        Ok(text) => line(&text),
        Err(error) => complain(&format!("cannot write JSON: {error}")),
    }
}

/// A count of bytes for a person: bytes, KiB, MiB or GiB, rounded down.
pub fn bytes_text(bytes: u64) -> String {
    let units = [(1_u64 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")];
    for (size, unit) in units {
        if bytes >= size {
            let whole = bytes.checked_div(size).unwrap_or(0);
            return format!("{whole} {unit}");
        }
    }
    format!("{bytes} B")
}

/// Milliseconds as whole days, rounded down.
pub fn days(ms: u64) -> u64 {
    ms.checked_div(86_400_000).unwrap_or(0)
}
