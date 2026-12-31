//! Journal conflicts: when two copies of the history disagree, the merge stops for a person.
//! `smriti conflicts` lists them (sorted by id), `smriti conflicts show <id>` puts the readings
//! side by side, and `smriti resolve` previews or carries out one choice, recorded with who
//! decided, why and when. Every message says what is stopped, what each choice does, and the
//! exact command to run. The engine refuses a choice the conflict's kind does not allow; the
//! program then names the allowed ones as commands.

use serde_json::{Value, json};
use smriti_engine::{
    ChoiceKind, Conflict, Decider, EngineError, HostClock, ReadingView, ResolveError,
    SystemHostClock, choice_name,
};

use crate::args::{Choice, Resolve};
use crate::config::Loaded;
use crate::ids::place_text;
use crate::out::{self, CliError, EXIT_OK, ErrorClass};

/// The conflicts, sorted by id.
fn listed(loaded: &Loaded) -> Result<Vec<Conflict>, CliError> {
    let mut found =
        smriti_engine::conflicts(&loaded.engine).map_err(|error| engine_error(loaded, error))?;
    found.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(found)
}

/// `smriti conflicts [--json]`.
pub fn list(loaded: &Loaded, json: bool) -> Result<u8, CliError> {
    let found = listed(loaded)?;
    if json {
        out::json(&Value::Array(
            found.iter().map(|c| view(loaded, c)).collect(),
        ));
        return Ok(EXIT_OK);
    }
    if found.is_empty() {
        out::line("no conflicts: the places' journals agree");
        return Ok(EXIT_OK);
    }
    for conflict in &found {
        let stops = if conflict.kind.blocks_opening() {
            "stops the archive from opening"
        } else {
            "does not stop the archive"
        };
        out::line(&format!(
            "{}  {:?}: {}; {stops}",
            conflict.id,
            conflict.kind,
            conflict.kind.words()
        ));
        out::line(&format!(
            "    recommended: {}",
            command_for(loaded, &conflict.id, &recommended(loaded, conflict))
        ));
    }
    out::line("see one side by side with: smriti conflicts show <id>");
    Ok(EXIT_OK)
}

/// `smriti conflicts show <id> [--json]`.
pub fn show(loaded: &Loaded, id: &str, json: bool) -> Result<u8, CliError> {
    let found = listed(loaded)?;
    let Some(conflict) = found.iter().find(|conflict| conflict.id == id) else {
        let error = ResolveError::NoSuchConflict {
            id: id.to_owned(),
            open: found.iter().map(|conflict| conflict.id.clone()).collect(),
        };
        return Err(engine_error(loaded, EngineError::Resolve(error)));
    };
    if json {
        out::json(&view(loaded, conflict));
        return Ok(EXIT_OK);
    }
    out::line(conflict.to_string().trim_end());
    for place in &loaded.places {
        out::line(&format!(
            "  place {} is {}",
            short_place(place.id),
            place.name
        ));
    }
    out::line("what each choice does, and the command:");
    for kind in conflict.kind.choices() {
        let choice = example_choice(loaded, conflict, *kind);
        out::line(&format!(
            "  {}: {}",
            choice_name(*kind),
            choice_effect(&choice)
        ));
        out::line(&format!("    {}", command_for(loaded, id, &choice)));
    }
    out::line("add --preview to see the files a choice would change, without changing them");
    Ok(EXIT_OK)
}

/// `smriti resolve <id> <choice> --by <name> [--note <text>] [--at <ms>] [--preview]`.
pub fn resolve(loaded: &Loaded, resolve: &Resolve) -> Result<u8, CliError> {
    let choice = engine_choice(loaded, &resolve.choice)?;
    let id = resolve.conflict.as_str();
    let fail = |error: EngineError| engine_error(loaded, error);
    if resolve.preview {
        let shown = smriti_engine::preview(&loaded.engine, id, &choice).map_err(fail)?;
        out::line(shown.to_string().trim_end());
        out::line(&format!(
            "to do it: {}",
            command_for(loaded, id, &resolve.choice)
        ));
        return Ok(EXIT_OK);
    }
    let decider = Decider {
        who: resolve.by.as_deref().unwrap_or_default(),
        note: resolve.note.as_deref().unwrap_or_default(),
        at_ms: resolve
            .at_ms
            .unwrap_or_else(|| SystemHostClock::new().now_ms()),
    };
    let done = smriti_engine::resolve(&loaded.engine, id, &choice, decider).map_err(fail)?;
    let name = choice_name(done.decision.choice);
    if done.already {
        out::line(&format!(
            "{id} was resolved this way before ({name} by {}); nothing done again",
            done.decision.by
        ));
    } else {
        out::line(&format!("resolved {id}: {name}, by {}", done.decision.by));
        out::line(done.preview.to_string().trim_end());
    }
    out::line("next: smriti check (opens the archive and goes on)");
    Ok(EXIT_OK)
}

/// The engine's choice for the one given on the command line.
fn engine_choice(loaded: &Loaded, choice: &Choice) -> Result<smriti_engine::Choice, CliError> {
    Ok(match choice {
        Choice::Keep(name) => {
            let place = loaded
                .place(name)
                .ok_or_else(|| CliError::usage(format!("no place {name} in the config")))?;
            smriti_engine::Choice::KeepReading(place.id)
        }
        Choice::Both => smriti_engine::Choice::KeepBoth,
        Choice::NewWriter => smriti_engine::Choice::ResumeAsNewWriter,
        Choice::Defer => smriti_engine::Choice::Defer,
        Choice::Restore(path) => smriti_engine::Choice::RestoreFromPlace(path.clone()),
    })
}

/// The command-line choice for the engine's, with places by name.
fn cli_choice(loaded: &Loaded, choice: &smriti_engine::Choice) -> Choice {
    match choice {
        smriti_engine::Choice::KeepReading(place) => Choice::Keep(loaded.place_name(*place)),
        smriti_engine::Choice::KeepBoth => Choice::Both,
        smriti_engine::Choice::ResumeAsNewWriter => Choice::NewWriter,
        smriti_engine::Choice::Defer => Choice::Defer,
        smriti_engine::Choice::RestoreFromPlace(path) => Choice::Restore(path.clone()),
    }
}

/// The conflict's recommended choice, as a person types it.
fn recommended(loaded: &Loaded, conflict: &Conflict) -> Choice {
    cli_choice(loaded, &conflict.recommended)
}

/// A choice of `kind` for this conflict, with what it names filled in where it can be: the
/// recommended or first sound reading's place, or a folder to name.
fn example_choice(loaded: &Loaded, conflict: &Conflict, kind: ChoiceKind) -> Choice {
    if conflict.recommended.kind() == kind {
        return recommended(loaded, conflict);
    }
    match kind {
        ChoiceKind::KeepReading => {
            let sound = conflict.readings.iter().find(|reading| reading.sound);
            let place = sound.map_or_else(|| "<place>".to_owned(), |r| loaded.place_name(r.place));
            Choice::Keep(place)
        }
        ChoiceKind::KeepBoth => Choice::Both,
        ChoiceKind::ResumeAsNewWriter => Choice::NewWriter,
        ChoiceKind::Defer => Choice::Defer,
        ChoiceKind::RestoreFromPlace => Choice::Restore("<folder of an old copy>".into()),
    }
}

/// The exact command for a choice.
fn command_for(loaded: &Loaded, id: &str, choice: &Choice) -> String {
    let config = loaded.path.display();
    format!(
        "smriti --config {config} resolve {id} {} --by <name> --note \"<why>\"",
        choice_flag(choice)
    )
}

/// What a choice does, in a person's words.
pub fn choice_effect(choice: &Choice) -> String {
    match choice {
        Choice::Keep(place) => {
            format!("keep the reading held at {place}; the other readings are set aside, kept")
        }
        Choice::Both => "keep the earliest reading and give the others' corrections again, in \
                         order"
            .to_owned(),
        Choice::NewWriter => "set the disputed record and what followed it aside, kept, and \
                              write under a new writer from now on"
            .to_owned(),
        Choice::Defer => "change nothing on disk; leave the record out of the merge until \
                          decided, and write under a new writer meanwhile"
            .to_owned(),
        Choice::Restore(path) => {
            format!("copy a sound reading of the record from {}", path.display())
        }
    }
}

/// The command-line form of a choice.
pub fn choice_flag(choice: &Choice) -> String {
    match choice {
        Choice::Keep(place) => format!("--keep {place}"),
        Choice::Both => "--both".to_owned(),
        Choice::NewWriter => "--new-writer".to_owned(),
        Choice::Defer => "--defer".to_owned(),
        Choice::Restore(path) => format!("--restore-from {}", path.display()),
    }
}

/// An engine error as a message that says what to do, with place names and commands.
fn engine_error(loaded: &Loaded, error: EngineError) -> CliError {
    if let EngineError::Resolve(resolve) = &error {
        return resolve_error(loaded, resolve);
    }
    CliError::engine("conflicts")(error)
}

/// A resolution's error, with place names and commands.
fn resolve_error(loaded: &Loaded, resolve: &ResolveError) -> CliError {
    let class = ErrorClass::of_resolve(resolve);
    let message = match resolve {
        ResolveError::NoSuchConflict { id, open } if open.is_empty() => {
            format!("no open conflict {id}; there are none open")
        }
        ResolveError::NoSuchConflict { id, open } => format!(
            "no open conflict {id}; open: {}. List them with: smriti conflicts",
            open.join(", ")
        ),
        ResolveError::ChoiceNotAllowed {
            id,
            choice,
            allowed,
            kind,
        } => not_allowed(loaded, id, (*choice, *kind), allowed),
        ResolveError::NoSoundReading { id, sound_at, .. } => {
            let names: Vec<String> = sound_at.iter().map(|p| loaded.place_name(*p)).collect();
            format!(
                "{id}: that place has no sound reading; sound at: {}",
                names.join(", ")
            )
        }
        ResolveError::NotOnlyCorrections { .. }
        | ResolveError::RestoreSourceUnfit { .. }
        | ResolveError::NoDecider
        | ResolveError::AlreadyResolved { .. }
        | ResolveError::CannotWrite { .. }
        | ResolveError::NoKey { .. } => format!("cannot resolve: {resolve}"),
        _ => format!("cannot resolve: {resolve}"),
    };
    CliError::of(class, message)
}

/// The message for a choice the kind does not allow: the allowed ones as commands.
fn not_allowed(
    loaded: &Loaded,
    id: &str,
    (choice, kind): (ChoiceKind, smriti_engine::ConflictKind),
    allowed: &[ChoiceKind],
) -> String {
    let commands: Vec<String> = allowed
        .iter()
        .map(|allowed| {
            let flag = match allowed {
                ChoiceKind::KeepReading => "--keep <place>".to_owned(),
                ChoiceKind::RestoreFromPlace => "--restore-from <folder>".to_owned(),
                ChoiceKind::KeepBoth | ChoiceKind::ResumeAsNewWriter | ChoiceKind::Defer => {
                    choice_flag(&cli_choice(loaded, &plain_choice(*allowed)))
                }
            };
            format!("smriti resolve {id} {flag} --by <name>")
        })
        .collect();
    format!(
        "{} is not allowed for {id} ({kind:?}: {}); allowed, the recommended first: {}",
        choice_name(choice),
        kind.words(),
        commands.join(" | ")
    )
}

/// The engine choice of a kind that names nothing.
fn plain_choice(kind: ChoiceKind) -> smriti_engine::Choice {
    match kind {
        ChoiceKind::KeepBoth => smriti_engine::Choice::KeepBoth,
        ChoiceKind::ResumeAsNewWriter => smriti_engine::Choice::ResumeAsNewWriter,
        ChoiceKind::Defer | ChoiceKind::KeepReading | ChoiceKind::RestoreFromPlace => {
            smriti_engine::Choice::Defer
        }
    }
}

/// The first 8 hex digits of a place id, as the engine's words show it.
fn short_place(id: smriti_core::PlaceId) -> String {
    smriti_store::to_hex(&id.0).chars().take(8).collect()
}

/// A conflict as JSON, with place names.
fn view(loaded: &Loaded, conflict: &Conflict) -> Value {
    let choices: Vec<&str> = conflict
        .kind
        .choices()
        .iter()
        .map(|k| choice_name(*k))
        .collect();
    json!({
        "id": conflict.id,
        "kind": format!("{:?}", conflict.kind),
        "words": conflict.kind.words(),
        "blocks_opening": conflict.kind.blocks_opening(),
        "choices": choices,
        "recommended": choice_flag(&recommended(loaded, conflict)),
        "record": conflict.number,
        "writer": place_text(conflict.writer),
        "waiting_behind": conflict.held,
        "decided": conflict.decision.as_ref().map(|d| choice_name(d.choice)),
        "readings": conflict.readings.iter().map(|r| reading(loaded, r)).collect::<Vec<Value>>(),
    })
}

/// One reading as JSON.
fn reading(loaded: &Loaded, reading: &ReadingView) -> Value {
    json!({
        "place": loaded.place_name(reading.place),
        "sound": reading.sound,
        "size": reading.size,
        "sha256": smriti_store::to_hex(&reading.sha256),
        "written_at_ms": reading.written_at.map(|at| at.0),
        "facts": reading.facts.iter().map(|fact| fact.words.clone()).collect::<Vec<String>>(),
    })
}
