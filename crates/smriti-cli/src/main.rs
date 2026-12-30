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
mod seal_keys;
mod session;
mod settings;
mod show;
mod status;
mod tenant_keys;

use std::process::ExitCode;

use args::{Args, Command};
use out::{CliError, EXIT_OK};

/// Reads the command line, runs the command, and exits with its code.
fn main() -> ExitCode {
    let args = match args::parse(std::env::args_os()) {
        Ok(args) => args,
        Err(error) => {
            // Help and version are printed here with exit code 0, usage errors with 2.
            let code = u8::try_from(error.exit_code()).unwrap_or(2);
            if error.print().is_err() {
                return ExitCode::from(2);
            }
            return ExitCode::from(code);
        }
    };
    let result = run(args);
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
        Command::Completions(shell) => {
            args::completions(*shell);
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
        Command::SealKey(action) => seal_keys::run(action, &args.config, args.json),
    }
}
