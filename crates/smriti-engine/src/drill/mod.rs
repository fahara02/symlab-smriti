//! The restore drill: draw objects by a seed (or take a chosen list), restore each from each
//! place into a scratch folder, verify its SHA-256, and write a record of what was proved —
//! objects, places, results, times and the journal's head — signed with ed25519. The record is
//! checked offline by [`verify_drill`]; a place is "proved restorable" only if every drawn
//! object came back whole from it.

mod hook;
mod key;
mod rebuild;
mod record;
mod sample;

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

use smriti_layout::ObjectId;
use smriti_layout::native;
use smriti_store::{Place, PlaceError, PlaceId, copy_hashing, to_hex};

use crate::clock::HostClock;

pub use hook::{DRILL_FOLDER, DrillRequest, SignedDrill, read_drill_records};
pub use key::{DRILL_KEY_HEADER, DrillKey, DrillKeyError};
pub use rebuild::{REBUILT_INDEX_FILE, RebuildMatch, RebuildReport};
pub use record::{DRILL_RECORD_HEADER, DrillVerifyError, sign_record, verify_drill};
pub use sample::{Selection, sample, score};

/// The last committed record of the journal when the drill began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalHead {
    /// Its number.
    pub number: u64,
    /// Its chain hash.
    pub hash: [u8; 32],
}

/// A place a drill restores from.
#[derive(Clone, Copy)]
pub struct DrillSource<'a> {
    /// The place.
    pub place: &'a dyn Place,
}

/// What restoring one object from one place found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The bytes came back and hash to the object's id.
    Restored,
    /// The place has no copy.
    Missing,
    /// The bytes came back with another hash.
    Damaged,
    /// The restore could not be done.
    Failed(DrillFailure),
}

/// Why a restore could not be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrillFailure {
    /// The place did not answer, or answered with a store error.
    Unreachable,
    /// The place refused.
    Refused,
    /// The sealed copy could not be opened (wrong key, damage).
    Sealing,
    /// Reading failed part way.
    Io,
    /// The scratch folder could not take the bytes.
    Scratch,
}

/// One object restored (or not) from one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrillResult {
    /// The object.
    pub object: ObjectId,
    /// The place.
    pub place: PlaceId,
    /// What happened.
    pub outcome: Outcome,
    /// Bytes restored.
    pub bytes: u64,
    /// Time taken, in milliseconds of the host clock.
    pub elapsed_ms: u64,
}

/// What a drill proved about one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every drawn object came back whole from this place.
    ProvedRestorable,
    /// At least one drawn object did not.
    NotProved,
    /// No object was drawn.
    NothingTried,
}

/// The verdict on one place and its counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceVerdict {
    /// The place.
    pub place: PlaceId,
    /// The verdict.
    pub verdict: Verdict,
    /// Objects restored whole.
    pub restored: u32,
    /// Objects missing, damaged or failed.
    pub failed: u32,
}

/// Everything a drill did, as signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillRecord {
    /// How the objects were chosen.
    pub selection: Selection,
    /// When it began, host clock, milliseconds.
    pub started_ms: u64,
    /// When it ended.
    pub finished_ms: u64,
    /// The journal's head when it began, if the journal had a record.
    pub journal_head: Option<JournalHead>,
    /// The objects, in drill order.
    pub objects: Vec<ObjectId>,
    /// The places, in drill order.
    pub places: Vec<PlaceId>,
    /// One result per object and place, objects first.
    pub results: Vec<DrillResult>,
    /// One verdict per place.
    pub verdicts: Vec<PlaceVerdict>,
    /// What a rebuild drill measured; `None` for a restore drill.
    pub rebuild: Option<RebuildReport>,
}

/// How a drill is run.
pub struct DrillPlan<'a> {
    /// Which objects.
    pub selection: Selection,
    /// From which places.
    pub sources: Vec<DrillSource<'a>>,
    /// A folder outside every place for the restored bytes; emptied of them as it goes.
    pub scratch: &'a Path,
    /// The journal's head at the start.
    pub journal_head: Option<JournalHead>,
    /// The clock results are timed by.
    pub clock: &'a dyn HostClock,
}

/// Bytes copied at a time.
const BUFFER_BYTES: u32 = 65_536;

/// Runs `plan` over the archive's objects, `candidates`.
pub fn run_drill(plan: &DrillPlan<'_>, candidates: impl Iterator<Item = ObjectId>) -> DrillRecord {
    let started_ms = plan.clock.now_ms();
    let objects = sample(&plan.selection, candidates);
    let places: Vec<PlaceId> = plan
        .sources
        .iter()
        .map(|source| source.place.id())
        .collect();
    let mut results = Vec::new();
    for object in &objects {
        for source in &plan.sources {
            results.push(restore_one(plan, source.place, object));
        }
    }
    let verdicts = verdicts(&places, objects.len(), &results);
    DrillRecord {
        selection: plan.selection.clone(),
        started_ms,
        finished_ms: plan.clock.now_ms(),
        journal_head: plan.journal_head,
        objects,
        places,
        results,
        verdicts,
        rebuild: None,
    }
}

/// The verdict on each place from the results; the record's own verdicts must equal these.
pub fn verdicts(places: &[PlaceId], objects: usize, results: &[DrillResult]) -> Vec<PlaceVerdict> {
    places
        .iter()
        .map(|place| {
            let mine = results.iter().filter(|result| result.place == *place);
            let restored = mine
                .clone()
                .filter(|result| result.outcome == Outcome::Restored)
                .count();
            let failed = mine.count().saturating_sub(restored);
            let verdict = if objects == 0 {
                Verdict::NothingTried
            } else if restored == objects && failed == 0 {
                Verdict::ProvedRestorable
            } else {
                Verdict::NotProved
            };
            PlaceVerdict {
                place: *place,
                verdict,
                restored: u32::try_from(restored).unwrap_or(u32::MAX),
                failed: u32::try_from(failed).unwrap_or(u32::MAX),
            }
        })
        .collect()
}

fn restore_one(plan: &DrillPlan<'_>, place: &dyn Place, object: &ObjectId) -> DrillResult {
    let started = plan.clock.now_ms();
    let (outcome, bytes) = restore_bytes(plan.scratch, place, object);
    DrillResult {
        object: *object,
        place: place.id(),
        outcome,
        bytes,
        elapsed_ms: plan.clock.now_ms().saturating_sub(started),
    }
}

/// Streams the copy into a new scratch file, hashing it, then removes the file.
fn restore_bytes(scratch: &Path, place: &dyn Place, object: &ObjectId) -> (Outcome, u64) {
    let Ok(key) = native::content_key(object) else {
        return (Outcome::Failed(DrillFailure::Io), 0);
    };
    let mut reader = match place.get(&key) {
        Ok(reader) => reader,
        Err(error) => return (failure_of(&error), 0),
    };
    let path = scratch_path(scratch, place.id(), object);
    let Ok(mut file) = OpenOptions::new().write(true).create_new(true).open(&path) else {
        return (Outcome::Failed(DrillFailure::Scratch), 0);
    };
    let copied = copy_hashing(&mut reader, &mut file, BUFFER_BYTES);
    let synced = file.sync_all();
    drop(file);
    let _removed = fs::remove_file(&path);
    match (copied, synced) {
        (Ok((size, sha256)), Ok(())) if sha256 == object.0 => (Outcome::Restored, size),
        (Ok((size, _other)), Ok(())) => (Outcome::Damaged, size),
        (Ok((size, _hash)), Err(_error)) => (Outcome::Failed(DrillFailure::Scratch), size),
        (Err(_error), _synced) => (Outcome::Failed(DrillFailure::Io), 0),
    }
}

fn scratch_path(scratch: &Path, place: PlaceId, object: &ObjectId) -> PathBuf {
    scratch.join(format!("{place}-{}.restore", to_hex(&object.0)))
}

/// The outcome for a place's error before any byte came.
fn failure_of(error: &PlaceError) -> Outcome {
    match error {
        PlaceError::NotFound(_) => Outcome::Missing,
        PlaceError::Refused(_) => Outcome::Failed(DrillFailure::Refused),
        PlaceError::Sealing(_) => Outcome::Failed(DrillFailure::Sealing),
        PlaceError::Remote(_) | PlaceError::NotAPlace => Outcome::Failed(DrillFailure::Unreachable),
        PlaceError::InvalidKey(_)
        | PlaceError::Exists { .. }
        | PlaceError::FsyncFailed { .. }
        | PlaceError::ReadBackMismatch(_)
        | PlaceError::CloneRefused { .. }
        | PlaceError::DirectoryTooLarge { .. }
        | PlaceError::Crashed { .. }
        | PlaceError::Io { .. }
        | PlaceError::Internal(_) => Outcome::Failed(DrillFailure::Io),
        _ => Outcome::Failed(DrillFailure::Io),
    }
}
