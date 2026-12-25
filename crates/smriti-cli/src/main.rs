//! # smriti
//!
//! The program of Symlab Smriti: one static binary that adopts a tree, adds files, checks
//! copies, shows records, records a person's approval of a removal, rebuilds the index from the
//! places' files, and runs as the daemon. Everything it knows comes from one TOML file; see
//! `smriti init`.

mod args;
mod commands;
mod config;
mod conflicts;
mod daemon;
mod example;
mod ids;
mod lock;
mod out;
mod session;
mod settings;
mod show;
mod status;

use std::process::ExitCode;

use args::{Args, Command, USAGE};
use out::{CliError, EXIT_OK};

/// Reads the command line, runs the command, and exits with its code.
fn main() -> ExitCode {
    let result = args::parse(std::env::args().skip(1)).and_then(run);
    match result {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            out::complain(&error.message);
            ExitCode::from(error.code)
        }
    }
}

/// Runs one command; the exit code when it ran to its end.
fn run(args: Args) -> Result<u8, CliError> {
    let load = || config::load(&args.config);
    match &args.command {
        Command::Help => {
            out::line(USAGE);
            Ok(EXIT_OK)
        }
        Command::Version => {
            out::line(&format!("smriti {}", env!("CARGO_PKG_VERSION")));
            Ok(EXIT_OK)
        }
        Command::Init(path) => example::init(path),
        Command::Verify => commands::verify(&load()?),
        Command::Adopt(tree) => commands::adopt(&load()?, tree),
        Command::Add(files) => commands::add(&load()?, files),
        Command::Status => status::status(&load()?, args.json),
        Command::Check(all) => commands::check(&load()?, *all, args.json),
        Command::Show(target) => show::show(&load()?, target, args.json),
        Command::Remove {
            object,
            place,
            approve,
        } => commands::remove(&load()?, object, place.as_deref(), *approve),
        Command::RebuildIndex => commands::rebuild(&load()?),
        Command::Run => daemon::run(&load()?),
        Command::Conflicts => conflicts::list(&load()?, args.json),
        Command::ConflictShow(id) => conflicts::show(&load()?, id, args.json),
        Command::Resolve(resolve) => conflicts::resolve(&load()?, resolve),
    }
}
