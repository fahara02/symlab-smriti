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
  conflicts [show <id>]         journal conflicts that stopped the merge
  resolve <id> --keep <place> | --both | --new-writer | --defer | --restore-from <folder>
          --by <name> [--note <text>] [--at <ms>] [--preview]
                                a person's choice for one conflict
  run                           the daemon: work, sleep to the next deadline, repeat;
                                SIGTERM or Ctrl-C stops it

options:
  -c, --config <file>  the configuration (default: $SMRITI_CONFIG, else smriti.toml)
  --json               JSON output for status, show and check
  -h, --help           this text
  -V, --version        the version

exit codes: 0 done, 3 removal refused for now, 4 problems found, 5 index differs;
errors: 1 configuration, 2 usage, 6 settings, 7 place, 8 storage,
        9 journals disagree, 10 internal (a bug), 11 home in use, 12 choice not allowed,
        13 no such conflict, 14 cannot keep both, 15 no sound reading there,
        16 restore source unfit, 17 resolved before another way, 18 label refused";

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
    /// List the journal conflicts that stopped the merge.
    Conflicts,
    /// Show one conflict's readings side by side.
    ConflictShow(String),
    /// A person's choice for one conflict.
    Resolve(Resolve),
    /// Print the usage.
    Help,
    /// Print the version.
    Version,
}

/// A person's choice for one journal conflict, as the command line gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// `--keep <place>`: keep the reading of this place.
    Keep(String),
    /// `--both`: keep both readings.
    Both,
    /// `--new-writer`: go on writing under a new UUID.
    NewWriter,
    /// `--defer`: decide later.
    Defer,
    /// `--restore-from <path>`: copy a sound reading from this place folder (an old disk).
    Restore(PathBuf),
}

/// `smriti resolve <id> <choice> --by <name> [--note <text>] [--preview]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolve {
    /// The conflict's id.
    pub conflict: String,
    /// The choice.
    pub choice: Choice,
    /// Who decides; required unless previewing.
    pub by: Option<String>,
    /// Why, in the person's words.
    pub note: Option<String>,
    /// Show what the choice would do, and record nothing.
    pub preview: bool,
    /// The moment recorded with the decision, in milliseconds since 1970 (`--at`); the clock
    /// when not given.
    pub at_ms: Option<u64>,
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
    choices: Vec<Choice>,
    by: Option<String>,
    note: Option<String>,
    preview: bool,
    at_ms: Option<String>,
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
            "--keep" => raw
                .choices
                .push(Choice::Keep(value(&mut arguments, "--keep")?)),
            "--both" => raw.choices.push(Choice::Both),
            "--new-writer" => raw.choices.push(Choice::NewWriter),
            "--defer" => raw.choices.push(Choice::Defer),
            "--restore-from" => {
                let path = value(&mut arguments, "--restore-from")?;
                raw.choices.push(Choice::Restore(PathBuf::from(path)));
            }
            "--at" => raw.at_ms = Some(value(&mut arguments, "--at")?),
            "--by" => raw.by = Some(value(&mut arguments, "--by")?),
            "--note" => raw.note = Some(value(&mut arguments, "--note")?),
            "--preview" => raw.preview = true,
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
        "conflicts" => conflicts_of(rest)?,
        "resolve" => Command::Resolve(resolve_of(raw, one(name, rest)?)?),
        "help" => Command::Help,
        other => {
            return Err(CliError::usage(format!(
                "unknown command {other}; see smriti --help"
            )));
        }
    };
    Ok(command)
}

/// `conflicts`, or `conflicts show <id>`.
fn conflicts_of(rest: &[String]) -> Result<Command, CliError> {
    match rest {
        [] => Ok(Command::Conflicts),
        [show, id] if show == "show" => Ok(Command::ConflictShow(id.clone())),
        _ => Err(CliError::usage(
            "use: smriti conflicts, or smriti conflicts show <id>",
        )),
    }
}

/// The resolve command: exactly one choice, and who decides unless it is a preview.
fn resolve_of(raw: &Raw, conflict: String) -> Result<Resolve, CliError> {
    let [choice] = raw.choices.as_slice() else {
        return Err(CliError::usage(
            "resolve needs one choice: --keep <place>, --both, --new-writer, --defer or \
             --restore-from <folder>",
        ));
    };
    if raw.by.is_none() && !raw.preview {
        return Err(CliError::usage(
            "resolve needs --by <name>: the decision is recorded with who took it \
             (or add --preview to see what it would do)",
        ));
    }
    let at_ms =
        match &raw.at_ms {
            Some(text) => Some(text.parse::<u64>().map_err(|_| {
                CliError::usage(format!("--at {text}: give milliseconds since 1970"))
            })?),
            None => None,
        };
    Ok(Resolve {
        at_ms,
        conflict,
        choice: choice.clone(),
        by: raw.by.clone(),
        note: raw.note.clone(),
        preview: raw.preview,
    })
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
        let args = read("resolve c1 --keep one --by ana --preview").unwrap();
        let Command::Resolve(resolve) = args.command else {
            panic!("{:?}", args.command);
        };
        assert_eq!(resolve.choice, Choice::Keep("one".to_owned()));
        assert!(resolve.preview);
        assert_eq!(
            read("resolve c1 --both --defer --by a").unwrap_err().code,
            2
        );
        assert_eq!(read("resolve c1 --both").unwrap_err().code, 2);
        assert_eq!(
            read("conflicts show c1").unwrap().command,
            Command::ConflictShow("c1".into())
        );
    }
}
