//! The command line, read with clap: `-h`/`--help` on every command, `help <command>`,
//! `-V`/`--version`, suggestions for a mistyped command, `--` to end the options, colour only on
//! a terminal (and never with `NO_COLOR`), usage errors with exit code 2, and shell completions.
//! The program answers to `smriti` and to its short name `smr`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use clap::{Arg, Args as ClapArgs, CommandFactory, Parser, Subcommand};

use crate::config::DEFAULT_CONFIG;

/// What `--help` adds after the options: the exit codes scripts can rely on.
const EXIT_CODES: &str = "\
Exit codes:
  0 done            3 removal refused for now   4 problems found   5 index differs
  1 configuration   2 usage                     6 settings         7 place
  8 storage         9 journals disagree        10 internal (a bug) 11 home in use
 12 choice not allowed      13 no such conflict      14 cannot keep both
 15 no sound reading there  16 restore source unfit  17 resolved before another way
 18 label refused         19 journal behind the anchored head
 20 files changed meanwhile 21 correction refused
 22 seal key or escrow refused

The configuration comes from --config, else $SMRITI_CONFIG, else ./smriti.toml.
Messages go to standard error; results (and --json) to standard output.";

/// The whole command line as clap reads it.
#[derive(Debug, Parser)]
#[command(
    name = "smriti",
    version,
    about = "Keeps files safe for decades across places that each fail.",
    long_about = None,
    after_help = EXIT_CODES,
    propagate_version = true,
    disable_help_subcommand = false,
    arg_required_else_help = true
)]
struct Cli {
    /// The configuration file.
    #[arg(short, long, global = true, env = "SMRITI_CONFIG", value_name = "FILE")]
    config: Option<PathBuf>,
    /// Print results as JSON, for scripts (status, show, check, conflicts).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Sub,
}

/// The commands, as clap reads them.
#[derive(Debug, Subcommand)]
enum Sub {
    /// Write a commented example configuration.
    Init {
        /// Where to write it.
        config: PathBuf,
    },
    /// Check the configuration.
    Verify,
    /// Keep every file of an existing tree at the places, moving and renaming nothing.
    Adopt {
        /// The tree's root folder.
        tree: PathBuf,
    },
    /// Keep these files.
    Add {
        /// The files.
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Counts, places, copies by domain, the oldest check.
    Status,
    /// Run due checks and repairs until idle.
    Check {
        /// Also check every copy not checked within the last scan pause.
        #[arg(long)]
        all: bool,
    },
    /// An object's record and copies.
    Show {
        /// An object's id, or a file kept in the archive.
        target: String,
    },
    /// Approve removing one copy; the proof rule still decides.
    Remove(RemoveArgs),
    /// Rebuild the index from the places' files and compare it with the live one.
    #[command(name = "rebuild-index")]
    RebuildIndex,
    /// List the journal conflicts that stopped the merge, or show one.
    Conflicts {
        #[command(subcommand)]
        show: Option<ConflictsSub>,
    },
    /// Record a person's choice for one journal conflict.
    Resolve(ResolveArgs),
    /// Seal keys: make one, escrow it under a passphrase, restore or check it; the key ledger.
    #[command(name = "seal-key", subcommand)]
    SealKey(crate::seal_keys::SealKeySub),
    /// Run as the daemon: work, sleep to the next deadline, repeat; SIGTERM or Ctrl-C stops it.
    Run,
    /// Print a completion script for a shell (bash, zsh, fish, elvish, powershell).
    Completions {
        /// The shell.
        shell: clap_complete::Shell,
    },
}

/// `conflicts show <id>`.
#[derive(Debug, Subcommand)]
enum ConflictsSub {
    /// Show one conflict's readings side by side, with every allowed choice.
    Show {
        /// The conflict's id.
        id: String,
    },
}

/// `remove <id> --place <name> --approve`.
#[derive(Debug, ClapArgs)]
struct RemoveArgs {
    /// The object's id.
    object: String,
    /// The place whose copy goes.
    #[arg(long, value_name = "NAME")]
    place: Option<String>,
    /// Record the approval; without it nothing is recorded.
    #[arg(long)]
    approve: bool,
}

/// `resolve <id> <choice> --by <name> [--note <text>] [--at <ms>] [--preview]`.
#[derive(Debug, ClapArgs)]
#[command(group(clap::ArgGroup::new("choice").required(true).multiple(false)))]
struct ResolveArgs {
    /// The conflict's id.
    conflict: String,
    /// Keep the reading of this place.
    #[arg(long, group = "choice", value_name = "PLACE")]
    keep: Option<String>,
    /// Keep both readings, where both facts can stand.
    #[arg(long, group = "choice")]
    both: bool,
    /// Go on writing under a new writer.
    #[arg(long = "new-writer", group = "choice")]
    new_writer: bool,
    /// Decide later; everything not behind this conflict keeps working.
    #[arg(long, group = "choice")]
    defer: bool,
    /// Copy a sound reading from this place folder (an old disk).
    #[arg(long = "restore-from", group = "choice", value_name = "FOLDER")]
    restore_from: Option<PathBuf>,
    /// Who decides (recorded with the decision); not needed with --preview.
    #[arg(long, value_name = "NAME", required_unless_present = "preview")]
    by: Option<String>,
    /// Why, in the person's words.
    #[arg(long, value_name = "TEXT")]
    note: Option<String>,
    /// The moment recorded, in milliseconds since 1970; the clock when left out.
    #[arg(long, value_name = "MS")]
    at: Option<u64>,
    /// Show what the choice would do, and record nothing.
    #[arg(long)]
    preview: bool,
}

/// One command, as the rest of the program runs it.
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
    /// Print a shell completion script.
    Completions(clap_complete::Shell),
    /// A seal-key action.
    SealKey(crate::seal_keys::SealKeySub),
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

/// `smriti resolve`, read.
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
    /// The moment recorded with the decision (`--at`); the clock when not given.
    pub at_ms: Option<u64>,
}

/// The whole command line, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Args {
    /// The configuration file.
    pub config: PathBuf,
    /// Whether JSON was asked for.
    pub json: bool,
    /// The command.
    pub command: Command,
}

/// Reads the command line, the program's own name first. Help and version are printed by clap
/// with exit code 0; a usage error is printed with exit code 2: both come back as `Err`.
pub fn parse<I, T>(arguments: I) -> Result<Args, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    let arguments: Vec<OsString> = arguments.into_iter().map(Into::into).collect();
    let name = program_name(arguments.first().map(PathBuf::from).as_deref());
    let command = with_colour_flag(Cli::command())
        .bin_name(name)
        .color(colour_of(&arguments));
    let matches = command.try_get_matches_from(arguments)?;
    let cli = <Cli as clap::FromArgMatches>::from_arg_matches(&matches)?;
    Ok(Args {
        config: cli.config.unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG)),
        json: cli.json,
        command: command_of(cli.command),
    })
}

/// The name the program was called by (`smriti` or `smr`), for help and errors.
fn program_name(argument: Option<&Path>) -> String {
    let stem = argument
        .and_then(Path::file_stem)
        .and_then(|stem| stem.to_str());
    match stem {
        Some("smr") => "smr".to_owned(),
        _ => "smriti".to_owned(),
    }
}

/// The command with `--color <WHEN>`: auto (a terminal, unless NO_COLOR is set), always, never.
fn with_colour_flag(command: clap::Command) -> clap::Command {
    let flag = Arg::new("color")
        .long("color")
        .global(true)
        .value_name("WHEN")
        .value_parser(["auto", "always", "never"])
        .default_value("auto")
        .help("When to colour the help and errors");
    command.arg(flag)
}

/// The colour asked for by `--color`, before clap reads the rest; `auto` otherwise.
fn colour_of(arguments: &[OsString]) -> clap::ColorChoice {
    let given = arguments
        .windows(2)
        .find(|pair| pair.first().is_some_and(|flag| flag == "--color"))
        .and_then(|pair| pair.get(1))
        .and_then(|value| value.to_str());
    match given {
        Some("always") => clap::ColorChoice::Always,
        Some("never") => clap::ColorChoice::Never,
        _ => clap::ColorChoice::Auto,
    }
}

/// The program's command for what clap read.
fn command_of(sub: Sub) -> Command {
    match sub {
        Sub::Init { config } => Command::Init(config),
        Sub::Verify => Command::Verify,
        Sub::Adopt { tree } => Command::Adopt(tree),
        Sub::Add { files } => Command::Add(files),
        Sub::Status => Command::Status,
        Sub::Check { all } => Command::Check(all),
        Sub::Show { target } => Command::Show(target),
        Sub::Remove(remove) => Command::Remove {
            object: remove.object,
            place: remove.place,
            approve: remove.approve,
        },
        Sub::RebuildIndex => Command::RebuildIndex,
        Sub::Conflicts { show: None } => Command::Conflicts,
        Sub::Conflicts {
            show: Some(ConflictsSub::Show { id }),
        } => Command::ConflictShow(id),
        Sub::Resolve(resolve) => Command::Resolve(resolve_of(resolve)),
        Sub::SealKey(action) => Command::SealKey(action),
        Sub::Run => Command::Run,
        Sub::Completions { shell } => Command::Completions(shell),
    }
}

/// The resolve command; clap has already made sure exactly one choice was given.
fn resolve_of(args: ResolveArgs) -> Resolve {
    let choice = if let Some(place) = args.keep {
        Choice::Keep(place)
    } else if let Some(folder) = args.restore_from {
        Choice::Restore(folder)
    } else if args.both {
        Choice::Both
    } else if args.new_writer {
        Choice::NewWriter
    } else {
        Choice::Defer
    };
    Resolve {
        conflict: args.conflict,
        choice,
        by: args.by,
        note: args.note,
        preview: args.preview,
        at_ms: args.at,
    }
}

/// Writes the completion script for `shell` to standard output, for the name called by.
pub fn completions(shell: clap_complete::Shell) {
    let name = program_name(std::env::args_os().next().map(PathBuf::from).as_deref());
    let mut command = with_colour_flag(Cli::command());
    clap_complete::generate(shell, &mut command, name, &mut std::io::stdout());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> Result<Args, clap::Error> {
        parse(std::iter::once("smriti").chain(line.split_whitespace()))
    }

    fn code(line: &str) -> i32 {
        read(line).map_or_else(|error| error.exit_code(), |_| 0)
    }

    // covers: REQ-CLI-002
    #[test]
    fn the_command_line_is_read_as_established_tools_read_it() {
        let args = read("--config a.toml status --json").unwrap();
        assert_eq!(args.config, PathBuf::from("a.toml"));
        assert!(args.json);
        assert_eq!(args.command, Command::Status);
        let args = read("remove abc -c a.toml --place one --approve").unwrap();
        let expected = Command::Remove {
            object: "abc".to_owned(),
            place: Some("one".to_owned()),
            approve: true,
        };
        assert_eq!(args.command, expected);
        assert_eq!(read("check --all").unwrap().command, Command::Check(true));
        assert_eq!(
            read("conflicts show c1").unwrap().command,
            Command::ConflictShow("c1".into())
        );
    }

    // covers: REQ-CLI-002
    #[test]
    fn usage_errors_exit_2_and_help_and_version_exit_0() {
        for wrong in [
            "status extra",
            "--bogus status",
            "add",
            "statsu",
            "resolve c1 --both",
        ] {
            assert_eq!(code(wrong), 2, "{wrong}");
        }
        assert_eq!(code("resolve c1 --both --defer --by a"), 2);
        for asked in [
            "--help",
            "-h",
            "help",
            "help resolve",
            "resolve --help",
            "-V",
            "--version",
        ] {
            assert_eq!(code(asked), 0, "{asked}");
        }
        assert_eq!(code(""), 2);
    }

    // covers: REQ-CLI-002
    #[test]
    fn a_choice_and_who_decides_are_read_for_resolve() {
        let args = read("resolve c1 --keep one --by ana --preview").unwrap();
        let Command::Resolve(resolve) = args.command else {
            panic!("{:?}", args.command);
        };
        assert_eq!(resolve.choice, Choice::Keep("one".to_owned()));
        assert!(resolve.preview);
        let args = read("resolve c1 --defer --preview").unwrap();
        assert!(matches!(args.command, Command::Resolve(_)));
    }

    #[test]
    fn the_short_name_is_used_in_help_when_called_so() {
        let help = parse(["smr", "--help"]).unwrap_err().to_string();
        assert!(help.contains("smr"), "{help}");
        assert!(help.contains("Exit codes"), "{help}");
        assert_eq!(program_name(Some(Path::new("/usr/bin/smriti"))), "smriti");
        assert_eq!(program_name(Some(Path::new("smr.exe"))), "smr");
    }
}
