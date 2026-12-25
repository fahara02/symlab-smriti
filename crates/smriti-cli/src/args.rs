//! The command line, read by hand: a few words and flags need no parser crate.

use std::path::PathBuf;

use crate::config::DEFAULT_CONFIG;
use crate::out::CliError;

/// The environment variable that names the configuration file.
const CONFIG_VARIABLE: &str = "SMRITI_CONFIG";

/// What `smriti --help` prints.
pub const USAGE: &str = "\
usage: smriti [--config <file>] [--json] <command>

commands:
  init <config>                 write a commented example configuration
  verify                        check the configuration
  adopt <tree>                  keep every file of an existing tree at the places
  add <file>...                 keep these files
  status                        counts, places, copies by domain, oldest check, loss risk
  check [--all]                 run due checks and repairs until idle (--all: every
                                copy not checked within the last scan pause)
  show <id or file>             an object's record and copies
  remove <id> --place <name> --approve
                                approve removing one copy; the proof rule still decides
  rebuild-index                 rebuild the index from the places' files and compare
  run                           the daemon: work, sleep to the next deadline, repeat;
                                SIGTERM or Ctrl-C stops it

options:
  -c, --config <file>  the configuration (default: $SMRITI_CONFIG, else smriti.toml)
  --json               JSON output for status, show and check
  -h, --help           this text
  -V, --version        the version

exit codes: 0 done, 1 failed, 2 usage, 3 removal refused for now,
            4 problems found, 5 index differs";

/// One command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Write an example configuration.
    Init(PathBuf),
    /// Check the configuration.
    Verify,
    /// Adopt a tree.
    Adopt(PathBuf),
    /// Offer files.
    Add(Vec<PathBuf>),
    /// Show the state of the archive.
    Status,
    /// Run checks; every copy with `true`.
    Check(bool),
    /// Show one object.
    Show(String),
    /// Approve removing the copy of an object at a place.
    Remove {
        /// The object's id.
        object: String,
        /// The place's name or UUID.
        place: Option<String>,
        /// Whether `--approve` was given.
        approve: bool,
    },
    /// Rebuild the index and compare.
    RebuildIndex,
    /// The daemon.
    Run,
    /// Print the usage.
    Help,
    /// Print the version.
    Version,
}

/// The whole command line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// The configuration file.
    pub config: PathBuf,
    /// Whether JSON was asked for.
    pub json: bool,
    /// The command.
    pub command: Command,
}

/// The words and flags as given.
#[derive(Default)]
struct Raw {
    words: Vec<String>,
    config: Option<PathBuf>,
    place: Option<String>,
    json: bool,
    all: bool,
    approve: bool,
    help: bool,
    version: bool,
}

/// Reads the command line (without the program's name).
pub fn parse(arguments: impl Iterator<Item = String>) -> Result<Args, CliError> {
    let raw = read_raw(arguments)?;
    let config = raw
        .config
        .clone()
        .or_else(|| std::env::var_os(CONFIG_VARIABLE).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG));
    let command = if raw.help {
        Command::Help
    } else if raw.version {
        Command::Version
    } else {
        command_of(&raw)?
    };
    Ok(Args {
        config,
        json: raw.json,
        command,
    })
}

/// Sorts the arguments into words and flags.
fn read_raw(mut arguments: impl Iterator<Item = String>) -> Result<Raw, CliError> {
    let mut raw = Raw::default();
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "-c" | "--config" => {
                raw.config = Some(PathBuf::from(value(&mut arguments, "--config")?))
            }
            "--place" => raw.place = Some(value(&mut arguments, "--place")?),
            "--json" => raw.json = true,
            "--all" => raw.all = true,
            "--approve" => raw.approve = true,
            "-h" | "--help" => raw.help = true,
            "-V" | "--version" => raw.version = true,
            flag if flag.starts_with('-') && flag.len() > 1 => {
                return Err(CliError::usage(format!(
                    "unknown option {flag}; see smriti --help"
                )));
            }
            _ => raw.words.push(argument),
        }
    }
    Ok(raw)
}

/// The value after a flag.
fn value(arguments: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, CliError> {
    arguments
        .next()
        .ok_or_else(|| CliError::usage(format!("{flag} needs a value")))
}

/// The command the words name.
fn command_of(raw: &Raw) -> Result<Command, CliError> {
    let Some((name, rest)) = raw.words.split_first() else {
        return Err(CliError::usage("no command; see smriti --help"));
    };
    let command = match name.as_str() {
        "init" => Command::Init(PathBuf::from(one(name, rest)?)),
        "verify" => none(name, rest, Command::Verify)?,
        "adopt" => Command::Adopt(PathBuf::from(one(name, rest)?)),
        "add" if !rest.is_empty() => Command::Add(rest.iter().map(PathBuf::from).collect()),
        "add" => return Err(CliError::usage("add needs at least one file")),
        "status" => none(name, rest, Command::Status)?,
        "check" => none(name, rest, Command::Check(raw.all))?,
        "show" => Command::Show(one(name, rest)?),
        "remove" => Command::Remove {
            object: one(name, rest)?,
            place: raw.place.clone(),
            approve: raw.approve,
        },
        "rebuild-index" => none(name, rest, Command::RebuildIndex)?,
        "run" => none(name, rest, Command::Run)?,
        "help" => Command::Help,
        other => {
            return Err(CliError::usage(format!(
                "unknown command {other}; see smriti --help"
            )));
        }
    };
    Ok(command)
}

/// The one word a command takes.
fn one(name: &str, rest: &[String]) -> Result<String, CliError> {
    match rest {
        [word] => Ok(word.clone()),
        _ => Err(CliError::usage(format!("{name} takes one argument"))),
    }
}

/// A command that takes no word.
fn none(name: &str, rest: &[String], command: Command) -> Result<Command, CliError> {
    if rest.is_empty() {
        Ok(command)
    } else {
        Err(CliError::usage(format!("{name} takes no argument")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Args, CliError> {
        parse(line.split_whitespace().map(str::to_owned))
    }

    // covers: REQ-CLI-002
    #[test]
    #[allow(clippy::cognitive_complexity)]
    fn the_command_line_is_read_plainly() {
        let args = read("--config a.toml status --json").unwrap();
        assert_eq!(args.config, PathBuf::from("a.toml"));
        assert!(args.json);
        assert_eq!(args.command, Command::Status);
        let args = read("-c a.toml remove abc --place one --approve").unwrap();
        let expected = Command::Remove {
            object: "abc".to_owned(),
            place: Some("one".to_owned()),
            approve: true,
        };
        assert_eq!(args.command, expected);
        assert_eq!(read("check --all").unwrap().command, Command::Check(true));
        assert_eq!(read("status extra").unwrap_err().code, 2);
        assert_eq!(read("--bogus status").unwrap_err().code, 2);
        assert_eq!(read("").unwrap_err().code, 2);
        assert_eq!(read("add").unwrap_err().code, 2);
    }
}
