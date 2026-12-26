//! The commands that open the engine and write: verify, adopt, add, check, remove and
//! rebuild-index. Each opens the engine under the home lock, does its work, runs until idle,
//! and closes, which writes the index file.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use smriti_core::{Answer, CopyState, Decision, Failure, TimeMs};
use smriti_engine::{HostClock, Offer, SystemHostClock, rebuild_index};
use smriti_layout::native::manifest::ObjectManifest;

use crate::config::{self, Loaded};
use crate::ids::object_text;
use crate::out::{self, CliError, EXIT_DIFFERS, EXIT_OK, EXIT_PROBLEMS, EXIT_REFUSED, ErrorClass};
use crate::session;
use crate::show::{hash_file, object_named};
use crate::status::{Census, census, json_error, show_census};

/// The index file's name in the home folder, as the engine writes it.
const INDEX_FILE: &str = "index";

/// `smriti verify`.
pub fn verify(loaded: &Loaded) -> Result<u8, CliError> {
    let (problems, notes) = config::deeper_problems(loaded);
    for note in &notes {
        out::line(&format!("note: {note}"));
    }
    if !problems.is_empty() {
        return Err(CliError::of(ErrorClass::Settings, problems.join("; ")));
    }
    out::line(&format!(
        "config ok: {} places, home {}",
        loaded.places.len(),
        loaded.engine.home.display()
    ));
    Ok(EXIT_OK)
}

/// `smriti adopt <tree>`.
pub fn adopt(loaded: &Loaded, tree: &Path) -> Result<u8, CliError> {
    if !tree.is_dir() {
        return Err(CliError::failed(format!(
            "{} is not a folder",
            tree.display()
        )));
    }
    let mut session = session::open(loaded, false)?;
    let report = session
        .engine
        .adopt_tree(tree, &loaded.adopt, None)
        .map_err(CliError::engine("adopt"))?;
    let engine_report = session.engine.report().clone();
    let _index = session::close(session)?;
    out::line(&format!(
        "adopted {}: {} files offered, {} held back (stated hash differs), {} not objects",
        tree.display(),
        report.offered,
        report.held_back,
        report.not_objects
    ));
    out::line(&format!(
        "accepted {}, kept before {}, not accepted {}",
        engine_report.accepted, engine_report.already_accepted, engine_report.not_accepted
    ));
    for place in given_up_places(&engine_report.recent_failures) {
        out::line(&format!(
            "writes given up at place {}: it may be full or failing; \
             free space and run adopt again",
            loaded.place_name(place)
        ));
    }
    let complete = engine_report.not_accepted == 0 && report.held_back == 0;
    Ok(if complete { EXIT_OK } else { EXIT_PROBLEMS })
}

/// `smriti add <file>...`.
pub fn add(loaded: &Loaded, files: &[PathBuf]) -> Result<u8, CliError> {
    let mut offers = Vec::new();
    for path in files {
        offers.push(offer_of(path)?);
    }
    let mut session = session::open(loaded, false)?;
    for offer in &offers {
        let _answer = session
            .engine
            .offer(offer.clone())
            .map_err(CliError::engine("offer"))?;
    }
    session
        .engine
        .run_until_idle()
        .map_err(CliError::engine("run"))?;
    let mut kept_all = true;
    for offer in &offers {
        let kept = session
            .engine
            .record(offer.object())
            .map_err(CliError::engine("read the index"))?
            .is_some();
        kept_all &= kept;
        let word = if kept { "kept" } else { "not accepted" };
        let name = offer.manifest.names.join(" ");
        out::line(&format!("{word} {} {name}", object_text(offer.object())));
    }
    let _index = session::close(session)?;
    Ok(if kept_all { EXIT_OK } else { EXIT_PROBLEMS })
}

/// The offer of one file: its hash, size and name.
fn offer_of(path: &Path) -> Result<Offer, CliError> {
    if !path.is_file() {
        return Err(CliError::failed(format!(
            "{} is not a file",
            path.display()
        )));
    }
    let (size, hash) = hash_file(path)?;
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let absolute = fs::canonicalize(path)
        .map_err(|error| CliError::failed(format!("{}: {error}", path.display())))?;
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(hash),
        size,
        origin: "add".to_owned(),
        derived_from: None,
        foreign: Vec::new(),
        names: vec![name],
    };
    Ok(Offer {
        path: absolute,
        manifest,
    })
}

/// What `smriti check` did.
#[derive(Clone, Debug, Serialize)]
struct CheckReport {
    /// Copies read whole and found right during this run (checked, written or repaired).
    verified_this_run: u64,
    /// Copies written again from another copy.
    rewritten: u64,
    /// Faults of the world met during the run.
    failures: u64,
    /// The census after the run.
    census: Census,
}

/// `smriti check [--all]`.
pub fn check(loaded: &Loaded, all: bool, json: bool) -> Result<u8, CliError> {
    let start_ms = SystemHostClock::new().now_ms();
    let mut session = session::open(loaded, all)?;
    session
        .engine
        .run_until_idle()
        .map_err(CliError::engine("run"))?;
    let engine = &session.engine;
    let now = TimeMs(SystemHostClock::new().now_ms());
    let census = census(loaded, engine.index(), now)?;
    let report = engine.report();
    let report = CheckReport {
        verified_this_run: verified_since(engine.index(), TimeMs(start_ms))?,
        rewritten: report.receipts.saturating_sub(report.accepted),
        failures: report.failures,
        census,
    };
    let _index = session::close(session)?;
    show_check(&report, json)?;
    let copies = report.census.copies;
    let clean = copies.damaged == 0 && copies.missing == 0 && report.census.below_target == 0;
    Ok(if clean { EXIT_OK } else { EXIT_PROBLEMS })
}

/// Copies verified at or after `since`.
fn verified_since(index: &smriti_engine::Index, since: TimeMs) -> Result<u64, CliError> {
    let mut count: u64 = 0;
    for object in index.objects() {
        let record = index
            .record(object)
            .map_err(|error| CliError::failed(format!("index record: {error:?}")))?;
        let copies = record.iter().flat_map(|record| record.copies.iter());
        for copy in copies {
            if matches!(copy.state, CopyState::Verified { at } if at >= since) {
                count = count.saturating_add(1);
            }
        }
    }
    Ok(count)
}

/// Writes what check did.
fn show_check(report: &CheckReport, json: bool) -> Result<(), CliError> {
    if json {
        out::json(&serde_json::to_value(report).map_err(json_error)?);
        return Ok(());
    }
    out::line(&format!(
        "checked: {} copies read whole, {} written again, {} failures met",
        report.verified_this_run, report.rewritten, report.failures
    ));
    show_census(&report.census);
    Ok(())
}

/// `smriti remove <id> --place <name> --approve`.
pub fn remove(
    loaded: &Loaded,
    object: &str,
    place: Option<&str>,
    approve: bool,
) -> Result<u8, CliError> {
    let object = object_named(object)?;
    let place_text = place.ok_or_else(|| {
        CliError::usage("remove needs --place <name>: a removal is of one copy at one place")
    })?;
    if !approve {
        return Err(CliError::usage(
            "remove needs --approve: it records a person's decision",
        ));
    }
    let place = loaded
        .place(place_text)
        .ok_or_else(|| CliError::usage(format!("no place {place_text} in the config")))?;
    let decision = Decision::ApproveRemoval {
        object,
        place: place.id,
    };
    let (answer, state, reason) = decide(loaded, decision)?;
    if answer != Answer::Taken {
        out::line(&format!("refused: the archive answered {answer:?}"));
        return Ok(EXIT_REFUSED);
    }
    if state == Some(CopyState::Removed) {
        let shown = object_text(object);
        out::line(&format!("removed the copy of {shown} at {}", place.name));
        return Ok(EXIT_OK);
    }
    out::line(&format!(
        "not removed: {}. The approval is recorded and is carried out once the proof is at hand.",
        reason.unwrap_or("the proof rule is not met")
    ));
    Ok(EXIT_REFUSED)
}

/// What a removal decision came to: the archive's answer, the copy's state after the run, and
/// the reason a waiting removal gave.
type Decided = (Answer, Option<CopyState>, Option<&'static str>);

/// Gives the archive a removal decision and runs until idle.
fn decide(loaded: &Loaded, decision: Decision) -> Result<Decided, CliError> {
    let Decision::ApproveRemoval { object, place } = decision else {
        return Err(CliError::failed("only removals are decided here"));
    };
    let mut session = session::open(loaded, false)?;
    let engine = &mut session.engine;
    if engine
        .record(object)
        .map_err(CliError::engine("read"))?
        .is_none()
    {
        return Err(CliError::failed(format!(
            "no object {}",
            object_text(object)
        )));
    }
    let answer = engine
        .decide(decision)
        .map_err(CliError::engine("decide"))?;
    let state = engine
        .record(object)
        .map_err(CliError::engine("read"))?
        .and_then(|record| record.copy_at(place));
    let reason = waiting_reason(engine.report().recent_failures.as_slice(), object);
    let _index = session::close(session)?;
    Ok((answer, state, reason))
}

/// The reason the last waiting removal of `object` gave.
fn waiting_reason(failures: &[Failure], object: smriti_core::ObjectId) -> Option<&'static str> {
    failures.iter().rev().find_map(|failure| match failure {
        Failure::RemovalWaiting {
            object: waiting,
            reason,
        } if *waiting == object => Some(*reason),
        Failure::RemovalWaiting { .. }
        | Failure::WishFailed { .. }
        | Failure::TimedOut { .. }
        | Failure::HoldUnknown { .. }
        | Failure::BadCandidate { .. }
        | Failure::WriteGivenUp { .. }
        | Failure::UnknownObject { .. } => None,
    })
}

/// `smriti rebuild-index`: the index rebuilt from every place's files, compared with the live
/// index file byte for byte. Nothing is written.
pub fn rebuild(loaded: &Loaded) -> Result<u8, CliError> {
    let index = rebuild_index(&loaded.engine.places, &loaded.engine.settings)
        .map_err(CliError::engine("rebuild the index"))?;
    let rebuilt = index.bytes();
    out::line(&format!(
        "rebuilt index: {} objects, {} bytes",
        index.len(),
        rebuilt.len()
    ));
    let live_path = loaded.engine.home.join(INDEX_FILE);
    let live = match fs::read(&live_path) {
        Ok(bytes) => bytes,
        Err(error) => {
            out::line(&format!(
                "no live index file ({error}); smriti check writes one"
            ));
            return Ok(EXIT_DIFFERS);
        }
    };
    if live == rebuilt {
        out::line("live index file: the same, byte for byte");
        Ok(EXIT_OK)
    } else {
        out::line(&format!(
            "live index file: differs ({} bytes); smriti check writes it again",
            live.len()
        ));
        Ok(EXIT_DIFFERS)
    }
}

/// The places where the archive gave writes up, each once, in the order met.
fn given_up_places(failures: &[smriti_core::Failure]) -> Vec<smriti_core::PlaceId> {
    let mut places = Vec::new();
    for failure in failures {
        if let smriti_core::Failure::WriteGivenUp { place, .. } = failure
            && !places.contains(place)
        {
            places.push(*place);
        }
    }
    places
}
