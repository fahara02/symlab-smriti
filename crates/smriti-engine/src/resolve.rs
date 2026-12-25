//! Resolving a disagreement of the journals, for a person: list the conflicts, preview what a
//! choice would do without writing anything, then resolve, which carries the choice out in the
//! journal files (every byte kept in `journal-aside/`) and records who decided, why and when
//! beside the journal at every place. The engine then opens as usual.

use std::fmt;

use smriti_core::{Decision, ObjectId, PlaceId, WishAnswer};
use smriti_store::{FolderPlace, Key, Place};

use crate::config::EngineConfig;
use crate::conflicts::{self, Conflict, FactView, Found};
use crate::decisions::{self, Choice, DecisionRecord, Decisions, choice_name};
use crate::engine::as_place;
use crate::error::EngineError;
use crate::error::ResolveError;
use crate::journal;
use crate::kinds::ChoiceKind;
use crate::plan::plan;
use crate::rebuild::open_existing;
use crate::words::short;

/// One record file at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordRef {
    /// The place.
    pub place: PlaceId,
    /// The record's number.
    pub number: u64,
    /// Its writer.
    pub writer: PlaceId,
}

/// What a choice would do. Nothing is written to make it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The conflict.
    pub conflict: String,
    /// The choice.
    pub choice: Choice,
    /// Record files that would be written with the kept reading.
    pub written: Vec<RecordRef>,
    /// Record files that would be moved to `journal-aside/`, kept.
    pub set_aside: Vec<RecordRef>,
    /// Records that would stay on disk but out of the merge until decided.
    pub left_out: u64,
    /// Corrections of the other readings that would be given to the archive again.
    pub replayed: Vec<FactView>,
    /// Objects whose history would change.
    pub objects_affected: Vec<ObjectId>,
    /// The writer that would take over, if any.
    pub new_writer: Option<PlaceId>,
    /// Whether the writer's next record follows the kept reading; `Some(false)` means a new
    /// conflict will be listed there.
    pub chain_follows: Option<bool>,
}

/// Who decides, why, and when (milliseconds since 1970, as the caller gives it, so the same
/// decision always writes the same bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decider<'a> {
    /// Who decides.
    pub who: &'a str,
    /// Why, in their words.
    pub note: &'a str,
    /// When.
    pub at_ms: u64,
}

/// What `resolve` did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// The decision as recorded.
    pub decision: DecisionRecord,
    /// What was done.
    pub preview: Preview,
    /// True when the same decision had been carried out before: nothing was done again.
    pub already: bool,
}

/// One change to a record file.
pub(crate) enum Change {
    Write {
        position: usize,
        key: Key,
        bytes: Vec<u8>,
    },
    SetAside {
        position: usize,
        key: Key,
    },
}

/// A choice worked out against the files.
pub(crate) struct Plan {
    pub(crate) preview: Preview,
    pub(crate) changes: Vec<Change>,
    pub(crate) replay: Vec<Decision>,
    /// The place the decision names: the kept reading's, or the one restored from.
    pub(crate) named_place: Option<PlaceId>,
}

/// Every open disagreement of the journals at the configured places, deferred ones included.
pub fn conflicts(config: &EngineConfig) -> Result<Vec<Conflict>, EngineError> {
    let folders = open_existing(&config.places)?;
    let places: Vec<&dyn Place> = folders.iter().map(as_place).collect();
    let decisions = Decisions::load(&places)?;
    Ok(conflicts::find(&places, &decisions)?
        .into_iter()
        .map(|found| found.view)
        .collect())
}

/// What `choice` would do to conflict `id`, without writing anything.
pub fn preview(config: &EngineConfig, id: &str, choice: &Choice) -> Result<Preview, EngineError> {
    let folders = open_existing(&config.places)?;
    let places: Vec<&dyn Place> = folders.iter().map(as_place).collect();
    let decisions = Decisions::load(&places)?;
    let found = open_conflict(&places, &decisions, id)?;
    Ok(plan(&places, &found, choice)?.preview)
}

/// Carries out `choice` for conflict `id` and records it at every place, with who decided, why
/// and when. The same decision again does nothing and says so.
pub fn resolve(
    config: &EngineConfig,
    id: &str,
    choice: &Choice,
    decider: Decider<'_>,
) -> Result<Resolution, EngineError> {
    if decider.who.trim().is_empty() {
        return Err(EngineError::Resolve(ResolveError::NoDecider));
    }
    let folders = open_existing(&config.places)?;
    let places: Vec<&dyn Place> = folders.iter().map(as_place).collect();
    let decisions = Decisions::load(&places)?;
    if let Some(done) = already_done(&places, &decisions, id, choice)? {
        return Ok(done);
    }
    let found = open_conflict(&places, &decisions, id)?;
    let plan = plan(&places, &found, choice)?;
    for change in &plan.changes {
        apply(&folders, change)?;
    }
    let decision = DecisionRecord {
        conflict: id.to_owned(),
        seq: decisions
            .latest(id)
            .map_or(1, |latest| latest.seq.saturating_add(1)),
        record: (found.view.number, found.view.writer),
        choice: choice.kind(),
        place: plan.named_place,
        by: decider.who.to_owned(),
        note: decider.note.to_owned(),
        at_ms: decider.at_ms,
        new_writer: plan.preview.new_writer,
        replay: plan.replay,
    };
    for place in &places {
        decisions::write_decision(*place, &decision)?;
    }
    Ok(Resolution {
        decision,
        preview: plan.preview,
        already: false,
    })
}

/// The earlier decision, if the same choice was already carried out for `id`.
fn already_done(
    places: &[&dyn Place],
    decisions: &Decisions,
    id: &str,
    choice: &Choice,
) -> Result<Option<Resolution>, EngineError> {
    let Some(latest) = decisions.latest(id) else {
        return Ok(None);
    };
    let still_open = conflicts::find(places, decisions)?
        .iter()
        .any(|found| found.view.id == id);
    let same = latest.choice == choice.kind()
        && named(choice).is_none_or(|place| latest.place == Some(place));
    match (still_open, same) {
        (true, true) if latest.choice == ChoiceKind::Defer => {}
        (true, _) => return Ok(None),
        (false, false) => {
            return Err(EngineError::Resolve(ResolveError::AlreadyResolved {
                id: id.to_owned(),
                choice: latest.choice,
                by: latest.by.clone(),
            }));
        }
        (false, true) => {}
    }
    let preview = empty_preview(id, choice, latest.new_writer);
    Ok(Some(Resolution {
        decision: latest.clone(),
        preview,
        already: true,
    }))
}

/// The place a choice names, when it names one by id.
fn named(choice: &Choice) -> Option<PlaceId> {
    match choice {
        Choice::KeepReading(place) => Some(*place),
        Choice::KeepBoth
        | Choice::ResumeAsNewWriter
        | Choice::Defer
        | Choice::RestoreFromPlace(_) => None,
    }
}

/// The open conflict `id`, or an error naming the open ones.
fn open_conflict(
    places: &[&dyn Place],
    decisions: &Decisions,
    id: &str,
) -> Result<Found, EngineError> {
    let mut found = conflicts::find(places, decisions)?;
    let open: Vec<String> = found.iter().map(|found| found.view.id.clone()).collect();
    let position = found
        .iter()
        .position(|found| found.view.id == id)
        .ok_or_else(|| {
            EngineError::Resolve(ResolveError::NoSuchConflict {
                id: id.to_owned(),
                open,
            })
        })?;
    Ok(found.swap_remove(position))
}

pub(crate) fn empty_preview(id: &str, choice: &Choice, new_writer: Option<PlaceId>) -> Preview {
    Preview {
        conflict: id.to_owned(),
        choice: choice.clone(),
        written: Vec::new(),
        set_aside: Vec::new(),
        left_out: 0,
        replayed: Vec::new(),
        objects_affected: Vec::new(),
        new_writer,
        chain_follows: None,
    }
}

/// Carries out one change.
fn apply(folders: &[FolderPlace], change: &Change) -> Result<(), EngineError> {
    match change {
        Change::Write {
            position,
            key,
            bytes,
        } => {
            let folder = folders.get(*position).ok_or_else(cannot_write)?;
            if journal::put_record(folder, key, bytes) != WishAnswer::Done {
                return Err(cannot_write());
            }
            Ok(())
        }
        Change::SetAside { position, key } => {
            let folder = folders.get(*position).ok_or_else(cannot_write)?;
            journal::set_aside(folder, key)
        }
    }
}

/// The error when a record file of a resolution cannot be written.
fn cannot_write() -> EngineError {
    EngineError::Resolve(ResolveError::CannotWrite {
        what: "record file",
    })
}

impl fmt::Display for Preview {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = choice_name(self.choice.kind());
        writeln!(out, "preview of {name} for conflict {}:", self.conflict)?;
        for record in &self.set_aside {
            writeln!(
                out,
                "  set aside (kept): record {} at place {}",
                record.number,
                short(&record.place.0)
            )?;
        }
        for record in &self.written {
            writeln!(
                out,
                "  write the kept reading: record {} at place {}",
                record.number,
                short(&record.place.0)
            )?;
        }
        if self.left_out > 0 {
            writeln!(
                out,
                "  left out of the merge until decided: {} records",
                self.left_out
            )?;
        }
        self.outcome(out)
    }
}

impl Preview {
    /// What follows from the changes, in words.
    fn outcome(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        for fact in &self.replayed {
            writeln!(out, "  given again: {}", fact.words)?;
        }
        writeln!(
            out,
            "  objects whose history changes: {}",
            self.objects_affected.len()
        )?;
        if let Some(writer) = self.new_writer {
            writeln!(out, "  new writer: {}", short(&writer.0))?;
        }
        match self.chain_follows {
            Some(true) => writeln!(out, "  the writer's next record follows the kept reading"),
            Some(false) => writeln!(
                out,
                "  the writer's next record does NOT follow the kept reading: \
                 a new conflict will be listed there"
            ),
            None => Ok(()),
        }
    }
}
