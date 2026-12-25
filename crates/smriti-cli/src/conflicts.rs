//! The seam for journal conflicts: when two copies of the history disagree, the merge stops
//! for a person. `smriti conflicts`, `smriti conflicts show <id>` and `smriti resolve` are read
//! from the command line already; they are carried out once the engine offers its conflict
//! interface (the list of conflicts with readings side by side, a preview of a choice, and
//! `resolve(id, choice, who, note)`). Until then each says so plainly and changes nothing.
//!
//! When it lands: `conflicts` lists each conflict sorted by id, with its kind (the engine's
//! closed `ConflictKind`), what is stopped, its allowed choices and the recommended one, each
//! as the exact command to run; `resolve` refuses a choice the kind does not allow with
//! [`check_allowed`], and records nothing.

use crate::args::{Choice, Resolve};
use crate::config::Loaded;
use crate::out::{CliError, ErrorClass};

/// What every conflict command says until the engine's interface lands.
const NOT_YET: &str = "this smriti cannot read journal conflicts yet: the engine's conflict \
     interface is not in this build. Nothing was changed. If a command said the journals \
     disagree, leave the places as they are and update smriti";

/// `smriti conflicts [--json]`: a table of the conflicts, each with what is stopped.
pub fn list(_loaded: &Loaded, _json: bool) -> Result<u8, CliError> {
    Err(CliError::failed(NOT_YET))
}

/// `smriti conflicts show <id> [--json]`: the readings side by side (place, time, context).
pub fn show(_loaded: &Loaded, _conflict: &str, _json: bool) -> Result<u8, CliError> {
    Err(CliError::failed(NOT_YET))
}

/// `smriti resolve <id> <choice> --by <name> [--note <text>] [--preview]`.
pub fn resolve(_loaded: &Loaded, resolve: &Resolve) -> Result<u8, CliError> {
    // Until the engine gives each conflict's kind, every choice counts as allowed.
    let every = [
        Choice::Keep(String::new()),
        Choice::Both,
        Choice::NewWriter,
        Choice::Defer,
    ];
    check_allowed(&resolve.conflict, &resolve.choice, &every)?;
    let effect = choice_effect(&resolve.choice);
    Err(CliError::failed(format!(
        "{NOT_YET}. The choice asked for would {effect}"
    )))
}

/// What a choice does, in a person's words, for previews and confirmations.
pub fn choice_effect(choice: &Choice) -> String {
    match choice {
        Choice::Keep(place) => format!("keep the reading held at {place} and set the others aside"),
        Choice::Both => "keep both readings, each as its own record".to_owned(),
        Choice::NewWriter => {
            "leave the stopped records untouched on disk and go on writing under a new UUID"
                .to_owned()
        }
        Choice::Defer => "record that the decision waits; the merge stays stopped".to_owned(),
    }
}

/// The command-line form of a choice, as a person types it.
pub fn choice_flag(choice: &Choice) -> String {
    match choice {
        Choice::Keep(place) => format!("--keep {place}"),
        Choice::Both => "--both".to_owned(),
        Choice::NewWriter => "--new-writer".to_owned(),
        Choice::Defer => "--defer".to_owned(),
    }
}

/// Refuses a choice the conflict's kind does not allow, naming the allowed ones as commands.
/// A `--keep` choice is allowed when keeping a reading is, whatever the place.
pub fn check_allowed(conflict: &str, choice: &Choice, allowed: &[Choice]) -> Result<(), CliError> {
    let same = |other: &Choice| match (choice, other) {
        (Choice::Keep(_), Choice::Keep(_)) => true,
        (mine, theirs) => mine == theirs,
    };
    if allowed.iter().any(same) {
        return Ok(());
    }
    let commands: Vec<String> = allowed
        .iter()
        .map(|choice| {
            format!(
                "smriti resolve {conflict} {} --by <name>",
                choice_flag(choice)
            )
        })
        .collect();
    Err(CliError::of(
        ErrorClass::NotAllowed,
        format!(
            "{} is not allowed for conflict {conflict}; allowed: {}",
            choice_flag(choice),
            commands.join(" | ")
        ),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-CLI-011
    #[test]
    fn a_choice_the_kind_does_not_allow_is_refused_with_the_allowed_commands() {
        let allowed = [Choice::Keep("one".to_owned()), Choice::Defer];
        assert!(check_allowed("c1", &Choice::Keep("two".to_owned()), &allowed).is_ok());
        let refused = check_allowed("c1", &Choice::Both, &allowed).unwrap_err();
        assert_eq!(refused.code, 12);
        assert!(
            refused
                .message
                .contains("smriti resolve c1 --defer --by <name>")
        );
    }
}
