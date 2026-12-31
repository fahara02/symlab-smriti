//! What the program says: lines on standard output, errors on standard error, JSON for scripts,
//! and the exit codes. A closed output (a pipe whose reader left) is not an error of the work.

use std::fmt;
use std::io::{self, Write};

use smriti_engine::{EngineError, ResolveError};

/// The work was done.
pub const EXIT_OK: u8 = 0;
/// A removal was not carried out: the proof rule refused it for now.
pub const EXIT_REFUSED: u8 = 3;
/// The work was done and found problems: damaged or missing copies, or too few copies.
pub const EXIT_PROBLEMS: u8 = 4;
/// The rebuilt index differs from the live index file, or there is no live file.
pub const EXIT_DIFFERS: u8 = 5;

/// Every kind of error, each with its own stable exit code. Codes 3 to 5 are not errors but
/// outcomes of work done (see the constants above).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorClass {
    /// 1: the configuration file, or a file named on the command line, cannot be used.
    Config,
    /// 2: the command line is wrong.
    Usage,
    /// 6: the core's settings are not valid.
    Settings,
    /// 7: a place cannot be opened, or its folder is another place.
    Place,
    /// 8: reading or writing files failed: the layout, the journals, the home folder.
    Storage,
    /// 9: the places' journals disagree; the merge stopped for a person.
    Conflict,
    /// 10: the archive refused a command the program had to give, or broke its own rule: a bug.
    Internal,
    /// 11: another smriti program holds the home folder.
    Busy,
    /// 12: a choice not allowed for a conflict of that kind.
    NotAllowed,
    /// 13: no open conflict has the id given.
    NoSuchConflict,
    /// 14: keeping both readings does not fit: a reading adds more than corrections.
    NotOnlyCorrections,
    /// 15: the place chosen has no sound reading of the record.
    NoSoundReading,
    /// 16: the folder to restore from has no sound reading, or is not a place.
    RestoreSourceUnfit,
    /// 17: the conflict was resolved before with another choice.
    AlreadyResolved,
    /// 18: a label change the archive refuses.
    Label,
    /// 19: the journal does not reach the head file anchored outside; a person decides.
    Head,
    /// 20: the files changed after the person looked; look again.
    HeadChanged,
    /// 21: a correction the archive refuses.
    Correction,
    /// 22: a seal key or escrow bundle refused: unreadable, malformed, of another key, or a
    /// passphrase that does not open the bundle.
    Seal,
}

impl ErrorClass {
    /// Its exit code.
    pub const fn code(self) -> u8 {
        match self {
            ErrorClass::Config => 1,
            ErrorClass::Usage => 2,
            ErrorClass::Settings => 6,
            ErrorClass::Place => 7,
            ErrorClass::Storage => 8,
            ErrorClass::Conflict => 9,
            ErrorClass::Internal => 10,
            ErrorClass::Busy => 11,
            ErrorClass::NotAllowed => 12,
            ErrorClass::NoSuchConflict => 13,
            ErrorClass::NotOnlyCorrections => 14,
            ErrorClass::NoSoundReading => 15,
            ErrorClass::RestoreSourceUnfit => 16,
            ErrorClass::AlreadyResolved => 17,
            ErrorClass::Label => 18,
            ErrorClass::Head => 19,
            ErrorClass::HeadChanged => 20,
            ErrorClass::Correction => 21,
            ErrorClass::Seal => 22,
        }
    }

    /// The class of an engine error.
    pub const fn of_engine(error: &EngineError) -> ErrorClass {
        match error {
            EngineError::Settings(_) => ErrorClass::Settings,
            EngineError::Place { .. } | EngineError::WrongPlace { .. } | EngineError::S3 { .. } => {
                ErrorClass::Place
            }
            EngineError::Keys(_) => ErrorClass::Seal,
            EngineError::Layout(_) | EngineError::Journal(_) | EngineError::Home { .. } => {
                ErrorClass::Storage
            }
            EngineError::Stopped(_) => ErrorClass::Conflict,
            EngineError::Refused { .. } | EngineError::Fault(_) | EngineError::Index(_) => {
                ErrorClass::Internal
            }
            EngineError::Resolve(error) => ErrorClass::of_resolve(error),
            EngineError::Labels(_) => ErrorClass::Label,
            EngineError::Head(_) => ErrorClass::Head,
            EngineError::HeadChoiceNotAllowed { .. } => ErrorClass::NotAllowed,
            EngineError::HeadChanged { .. } => ErrorClass::HeadChanged,
            EngineError::Correction(_) => ErrorClass::Correction,
            EngineError::Volume(_) | EngineError::VolumeLogUnreadable(_) => ErrorClass::Storage,
            EngineError::NotAVolume(_)
            | EngineError::VolumeNotConfigured(_)
            | EngineError::VolumeAttached(_)
            | EngineError::VolumeNotBlank
            | EngineError::VolumeSetting(_) => ErrorClass::NotAllowed,
            _ => ErrorClass::Internal,
        }
    }

    /// The class of a resolution's error.
    pub const fn of_resolve(error: &ResolveError) -> ErrorClass {
        match error {
            ResolveError::NoSuchConflict { .. } => ErrorClass::NoSuchConflict,
            ResolveError::ChoiceNotAllowed { .. } => ErrorClass::NotAllowed,
            ResolveError::NotOnlyCorrections { .. } => ErrorClass::NotOnlyCorrections,
            ResolveError::NoSoundReading { .. } => ErrorClass::NoSoundReading,
            ResolveError::RestoreSourceUnfit { .. } => ErrorClass::RestoreSourceUnfit,
            ResolveError::NoDecider => ErrorClass::Usage,
            ResolveError::AlreadyResolved { .. } => ErrorClass::AlreadyResolved,
            ResolveError::CannotWrite { .. } => ErrorClass::Storage,
            ResolveError::NoKey { .. } => ErrorClass::Internal,
            _ => ErrorClass::Internal,
        }
    }

    /// What a person can do next, after the message.
    const fn advice(self) -> &'static str {
        match self {
            ErrorClass::Config => "",
            ErrorClass::Usage => "",
            ErrorClass::Settings => " Fix [settings] in the config; smriti verify checks it.",
            ErrorClass::Place => " Check the place's folder and its id in the config.",
            ErrorClass::Storage => " Check the folder is there, writable and not full.",
            ErrorClass::Conflict => {
                " Nothing more was written. See the conflicts with: smriti conflicts"
            }
            ErrorClass::Internal => " This is a bug in smriti; please report it with this line.",
            ErrorClass::Busy
            | ErrorClass::NotAllowed
            | ErrorClass::NoSuchConflict
            | ErrorClass::NotOnlyCorrections
            | ErrorClass::NoSoundReading
            | ErrorClass::RestoreSourceUnfit
            | ErrorClass::AlreadyResolved
            | ErrorClass::Label
            | ErrorClass::Correction
            | ErrorClass::Seal => "",
            ErrorClass::Head => {
                " Nothing was written: the journal is behind the head file kept outside the places."
            }
            ErrorClass::HeadChanged => " The files changed meanwhile; look at the situation again.",
        }
    }
}

/// Why a command stopped: its class, which gives the exit code, and one plain line.
#[derive(Debug)]
pub struct CliError {
    /// The exit code, from the class.
    pub code: u8,
    /// One plain line for a person.
    pub message: String,
}

impl CliError {
    /// An error of `class`.
    pub fn of(class: ErrorClass, message: impl Into<String>) -> CliError {
        CliError {
            code: class.code(),
            message: message.into(),
        }
    }

    /// The configuration or a named file cannot be used.
    pub fn failed(message: impl Into<String>) -> CliError {
        CliError::of(ErrorClass::Config, message)
    }

    /// The command line was wrong.
    pub fn usage(message: impl Into<String>) -> CliError {
        CliError::of(ErrorClass::Usage, message)
    }

    /// Wraps an engine error with what was being done, in its class.
    pub fn engine(doing: &'static str) -> impl FnOnce(EngineError) -> CliError {
        move |error| {
            let class = ErrorClass::of_engine(&error);
            let what = if let EngineError::Stopped(stop) = &error {
                format!("the places' journals disagree, so the merge stopped ({stop:?}).")
            } else {
                format!("{error}.")
            };
            CliError::of(class, format!("{doing}: {what}{}", class.advice()))
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use smriti_core::{Answer, InternalFault, PlaceId, RecordNo, Stop};

    // covers: REQ-CLI-010
    #[test]
    fn every_engine_error_has_a_stable_class_and_code() {
        let home = || std::io::Error::other("invented");
        let cases = [
            (EngineError::Settings(Vec::new()), 6),
            (
                EngineError::Home {
                    operation: "x",
                    error: home(),
                },
                8,
            ),
            (
                EngineError::Refused {
                    what: "x",
                    answer: Answer::Taken,
                },
                10,
            ),
            (EngineError::Fault(InternalFault { rule: "x" }), 10),
            (
                EngineError::Stopped(Stop::Conflict {
                    number: RecordNo(1),
                    writer: PlaceId([1; 16]),
                }),
                9,
            ),
        ];
        for (error, code) in cases {
            let made = CliError::engine("open")(error);
            assert_eq!(made.code, code, "{}", made.message);
        }
    }

    // covers: REQ-CLI-010
    #[test]
    fn the_error_codes_are_distinct_and_apart_from_outcomes() {
        let all = [
            ErrorClass::Config,
            ErrorClass::Usage,
            ErrorClass::Settings,
            ErrorClass::Place,
            ErrorClass::Storage,
            ErrorClass::Conflict,
            ErrorClass::Internal,
            ErrorClass::Busy,
            ErrorClass::NotAllowed,
            ErrorClass::NoSuchConflict,
            ErrorClass::NotOnlyCorrections,
            ErrorClass::NoSoundReading,
            ErrorClass::RestoreSourceUnfit,
            ErrorClass::AlreadyResolved,
            ErrorClass::Label,
            ErrorClass::Head,
            ErrorClass::HeadChanged,
            ErrorClass::Correction,
            ErrorClass::Seal,
        ];
        let mut codes: Vec<u8> = all.iter().map(|class| class.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), all.len());
        assert!(codes.iter().all(|code| ![0, 3, 4, 5].contains(code)));
    }
}
