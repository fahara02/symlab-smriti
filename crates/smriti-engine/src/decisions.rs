//! A person's decisions about records the journals disagree on, kept beside the journal at every
//! place as small create-only text files, `journal-decisions/<conflict>/<seq>.txt`, so they
//! travel with every copy of the archive. The latest decision of a conflict counts. Opening and
//! the rebuild read them: a deferred record and what its writer wrote after it stay out of the
//! merge, a new writer takes over from the old, and corrections kept from both readings are
//! given to the archive again once.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::ops::ControlFlow;
use std::path::PathBuf;

use smriti_core::{Decision, ObjectId, PlaceId};
use smriti_layout::native::manifest::{percent_decode, percent_encode};
use smriti_store::{Key, Listed, Place, Prefix, sha256_bytes, to_hex};

use crate::error::{EngineError, ResolveError};
use crate::journal;
use crate::kinds::ChoiceKind;

/// The folder of decisions, at every place.
pub const DECISIONS_FOLDER: &str = "journal-decisions";
/// The first line of a decision file.
const HEADER: &str = "smriti-decision 1";
/// The suffix of a decision file, and of the mark that its corrections were given again.
const DECISION_SUFFIX: &str = ".txt";
const APPLIED_SUFFIX: &str = ".applied";

/// What a person chose for a conflict. The choices that fit each kind are
/// [`ConflictKind::choices`](crate::ConflictKind::choices).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    /// The reading at this place is the record; the other readings are set aside, kept.
    KeepReading(PlaceId),
    /// The earliest reading is the record, and the corrections the other readings add are given
    /// to the archive again after it, in the order they were written.
    KeepBoth,
    /// The disputed record and what its writer wrote after it are set aside, kept; the engine
    /// writes under a new writer from now on.
    ResumeAsNewWriter,
    /// Nothing is changed on disk: the disputed record and what its writer wrote after it stay
    /// out of the merge until decided, and the engine writes under a new writer meanwhile.
    Defer,
    /// A sound reading of the record is copied from the place folder at this path (an old disk,
    /// a copy), which is only read.
    RestoreFromPlace(PathBuf),
}

impl Choice {
    /// The choice without its data.
    pub fn kind(&self) -> ChoiceKind {
        match self {
            Choice::KeepReading(_) => ChoiceKind::KeepReading,
            Choice::KeepBoth => ChoiceKind::KeepBoth,
            Choice::ResumeAsNewWriter => ChoiceKind::ResumeAsNewWriter,
            Choice::Defer => ChoiceKind::Defer,
            Choice::RestoreFromPlace(_) => ChoiceKind::RestoreFromPlace,
        }
    }
}

/// A choice kind's name, as written in decision files.
pub fn choice_name(kind: ChoiceKind) -> &'static str {
    match kind {
        ChoiceKind::KeepReading => "keep-reading",
        ChoiceKind::KeepBoth => "keep-both",
        ChoiceKind::ResumeAsNewWriter => "resume-as-new-writer",
        ChoiceKind::Defer => "defer",
        ChoiceKind::RestoreFromPlace => "restore-from-place",
    }
}

fn choice_of_name(name: &str) -> Option<ChoiceKind> {
    [
        ChoiceKind::KeepReading,
        ChoiceKind::KeepBoth,
        ChoiceKind::ResumeAsNewWriter,
        ChoiceKind::Defer,
        ChoiceKind::RestoreFromPlace,
    ]
    .into_iter()
    .find(|kind| choice_name(*kind) == name)
}

/// One decision, as recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionRecord {
    /// The conflict's id.
    pub conflict: String,
    /// Its place in the conflict's decisions, from 1; the latest counts.
    pub seq: u32,
    /// The disputed record: its number and writer.
    pub record: (u64, PlaceId),
    /// What was chosen.
    pub choice: ChoiceKind,
    /// The place it names: the kept reading's place, or the place a reading was restored from.
    pub place: Option<PlaceId>,
    /// Who decided.
    pub by: String,
    /// Why, in their words.
    pub note: String,
    /// When, as the person (or the program acting for them) gave it, in milliseconds since 1970.
    pub at_ms: u64,
    /// The writer that takes over, for a new-writer or deferring choice.
    pub new_writer: Option<PlaceId>,
    /// The corrections given to the archive again, for keeping both readings.
    pub replay: Vec<Decision>,
}

impl DecisionRecord {
    /// The decision file's text.
    pub fn to_text(&self) -> String {
        let (number, writer) = self.record;
        let mut text = format!("{HEADER}\nconflict {}\n", self.conflict);
        let _ok = writeln!(text, "record {number} {}", to_hex(&writer.0));
        let name = choice_name(self.choice);
        let _ok = match self.place {
            Some(place) => writeln!(text, "choice {name} {}", to_hex(&place.0)),
            None => writeln!(text, "choice {name}"),
        };
        let _ok = writeln!(text, "by {}", percent_encode(&self.by));
        let _ok = writeln!(text, "note {}", percent_encode(&self.note));
        let _ok = writeln!(text, "at {}", self.at_ms);
        if let Some(new_writer) = self.new_writer {
            let _ok = writeln!(text, "new-writer {}", to_hex(&new_writer.0));
        }
        for decision in &self.replay {
            let _ok = writeln!(text, "replay {}", replay_text(decision));
        }
        text
    }

    /// Reads a decision file's text; none if it is not one.
    pub fn from_text(text: &str) -> Option<DecisionRecord> {
        let mut lines = text.lines();
        if lines.next() != Some(HEADER) {
            return None;
        }
        let mut draft = Draft::default();
        for line in lines {
            draft.read(line)?;
        }
        draft.finish()
    }
}

/// A decision file being read.
#[derive(Default)]
struct Draft {
    conflict: Option<String>,
    record: Option<(u64, PlaceId)>,
    choice: Option<(ChoiceKind, Option<PlaceId>)>,
    by: Option<String>,
    note: Option<String>,
    at_ms: Option<u64>,
    new_writer: Option<PlaceId>,
    replay: Vec<Decision>,
}

impl Draft {
    fn read(&mut self, line: &str) -> Option<()> {
        let (word, rest) = line.split_once(' ')?;
        match word {
            "conflict" => self.conflict = Some(rest.to_owned()),
            "record" => {
                let (number, writer) = rest.split_once(' ')?;
                self.record = Some((number.parse().ok()?, place_of(writer)?));
            }
            "choice" => self.choice = Some(choice_of(rest)?),
            "by" => self.by = Some(percent_decode(rest)?),
            "note" => self.note = Some(percent_decode(rest)?),
            "at" => self.at_ms = Some(rest.parse().ok()?),
            "new-writer" => self.new_writer = Some(place_of(rest)?),
            "replay" => self.replay.push(replay_of(rest)?),
            _other => return None,
        }
        Some(())
    }

    fn finish(self) -> Option<DecisionRecord> {
        Some(DecisionRecord {
            conflict: self.conflict?,
            seq: 0,
            record: self.record?,
            choice: self.choice?.0,
            place: self.choice?.1,
            by: self.by?,
            note: self.note.unwrap_or_default(),
            at_ms: self.at_ms?,
            new_writer: self.new_writer,
            replay: self.replay,
        })
    }
}

/// A place id from its hex.
pub fn place_of(hex: &str) -> Option<PlaceId> {
    smriti_store::PlaceId::from_hex(hex).map(|id| PlaceId(id.0))
}

/// An object id from its hex.
fn object_of(hex: &str) -> Option<ObjectId> {
    smriti_layout::ObjectId::from_hex(hex).map(|id| ObjectId(id.0))
}

fn choice_of(text: &str) -> Option<(ChoiceKind, Option<PlaceId>)> {
    match text.split_once(' ') {
        Some((name, place)) => Some((choice_of_name(name)?, Some(place_of(place)?))),
        None => Some((choice_of_name(text)?, None)),
    }
}

/// A correction given again, as text.
fn replay_text(decision: &Decision) -> String {
    match decision {
        Decision::Withdraw { object } => format!("withdraw {}", to_hex(&object.0)),
        Decision::Hold { object } => format!("hold {}", to_hex(&object.0)),
        Decision::Release { object } => format!("release {}", to_hex(&object.0)),
        Decision::Link {
            object,
            derived_from,
        } => format!(
            "link {} {}",
            to_hex(&object.0),
            derived_from.map_or_else(|| "none".to_owned(), |origin| to_hex(&origin.0))
        ),
        Decision::ApproveRemoval { object, place } => {
            format!("approve-removal {} {}", to_hex(&object.0), to_hex(&place.0))
        }
        Decision::Resume { writer } => format!("resume {}", to_hex(&writer.0)),
    }
}

fn replay_of(text: &str) -> Option<Decision> {
    let mut words = text.split(' ');
    let kind = words.next()?;
    let object = object_of(words.next()?)?;
    let second = words.next();
    match (kind, second) {
        ("withdraw", None) => Some(Decision::Withdraw { object }),
        ("hold", None) => Some(Decision::Hold { object }),
        ("release", None) => Some(Decision::Release { object }),
        ("link", Some("none")) => Some(Decision::Link {
            object,
            derived_from: None,
        }),
        ("link", Some(origin)) => Some(Decision::Link {
            object,
            derived_from: Some(object_of(origin)?),
        }),
        ("approve-removal", Some(place)) => Some(Decision::ApproveRemoval {
            object,
            place: place_of(place)?,
        }),
        _other => None,
    }
}

/// Every decision found at the places, and which corrections were given again.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decisions {
    by_conflict: BTreeMap<String, Vec<DecisionRecord>>,
    applied: BTreeSet<(String, u32)>,
}

impl Decisions {
    /// Reads the decisions at every place.
    pub fn load(places: &[&dyn Place]) -> Result<Decisions, EngineError> {
        let prefix = Prefix::new(DECISIONS_FOLDER).map_err(|_key| no_key("decisions folder"))?;
        let mut found = Decisions::default();
        for place in places {
            let mut keys: Vec<Key> = Vec::new();
            let _end = place
                .list(&prefix, &mut |listed: Listed| {
                    keys.push(listed.key);
                    ControlFlow::Continue(())
                })
                .map_err(EngineError::Journal)?;
            for key in keys {
                found.take(*place, &key);
            }
        }
        Ok(found)
    }

    /// Takes one file of the decisions folder.
    fn take(&mut self, place: &dyn Place, key: &Key) {
        let mut parts = key.components().skip(1);
        let (Some(conflict), Some(name)) = (parts.next(), parts.next()) else {
            return;
        };
        if let Some(seq) = name
            .strip_suffix(APPLIED_SUFFIX)
            .and_then(|seq| seq.parse().ok())
        {
            let _new = self.applied.insert((conflict.to_owned(), seq));
            return;
        }
        let Some(seq) = name
            .strip_suffix(DECISION_SUFFIX)
            .and_then(|seq| seq.parse().ok())
        else {
            return;
        };
        let text = journal::read_record(place, key).and_then(|bytes| String::from_utf8(bytes).ok());
        let Some(mut record) = text.as_deref().and_then(DecisionRecord::from_text) else {
            return;
        };
        record.seq = seq;
        let list = self.by_conflict.entry(conflict.to_owned()).or_default();
        if !list.iter().any(|known| known.seq == seq) {
            list.push(record);
            list.sort_by_key(|known| known.seq);
        }
    }

    /// The latest decision of a conflict.
    pub fn latest(&self, conflict: &str) -> Option<&DecisionRecord> {
        self.by_conflict.get(conflict)?.last()
    }

    /// The latest decision of every conflict.
    fn latest_all(&self) -> impl Iterator<Item = &DecisionRecord> {
        self.by_conflict.values().filter_map(|list| list.last())
    }

    /// True when record `number` of `writer` stays out of the merge: a deferred conflict of
    /// its writer at or before it.
    pub fn left_out(&self, number: u64, writer: PlaceId) -> bool {
        self.latest_all().any(|decision| {
            decision.choice == ChoiceKind::Defer
                && decision.record.1 == writer
                && decision.record.0 <= number
        })
    }

    /// The writer the engine writes under: the configured one, or the one that took over from
    /// it, following each handing over.
    pub fn writer_for(&self, configured: PlaceId) -> PlaceId {
        let mut writer = configured;
        for _ in 0..self.by_conflict.len() {
            let next = self
                .latest_all()
                .filter(|decision| decision.record.1 == writer)
                .find_map(|decision| decision.new_writer);
            match next {
                Some(next) if next != writer => writer = next,
                Some(_) | None => break,
            }
        }
        writer
    }

    /// Latest keep-both decisions whose corrections have not been given again yet.
    pub fn pending_replays(&self) -> Vec<DecisionRecord> {
        self.latest_all()
            .filter(|decision| {
                decision.choice == ChoiceKind::KeepBoth && !decision.replay.is_empty()
            })
            .filter(|decision| {
                !self
                    .applied
                    .contains(&(decision.conflict.clone(), decision.seq))
            })
            .cloned()
            .collect()
    }
}

/// The writer that takes over from `writer` after a person's decision on `conflict`: derived,
/// so every place and every run agrees on it.
pub fn new_writer(writer: PlaceId, conflict: &str) -> PlaceId {
    let mut seed = b"smriti-new-writer ".to_vec();
    seed.extend_from_slice(&writer.0);
    seed.extend_from_slice(conflict.as_bytes());
    let digest = sha256_bytes(&seed);
    let mut id = [0_u8; 16];
    for (slot, byte) in id.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    PlaceId(id)
}

/// Writes a decision at a place, create-only.
pub fn write_decision(place: &dyn Place, record: &DecisionRecord) -> Result<(), EngineError> {
    let name = format!(
        "{DECISIONS_FOLDER}/{}/{:04}{DECISION_SUFFIX}",
        record.conflict, record.seq
    );
    put_text(place, &name, &record.to_text())
}

/// Marks at a place that a decision's corrections were given again.
pub fn mark_applied(place: &dyn Place, record: &DecisionRecord) -> Result<(), EngineError> {
    let name = format!(
        "{DECISIONS_FOLDER}/{}/{:04}{APPLIED_SUFFIX}",
        record.conflict, record.seq
    );
    put_text(place, &name, "applied\n")
}

fn put_text(place: &dyn Place, name: &str, text: &str) -> Result<(), EngineError> {
    let key = Key::new(name).map_err(|_key| no_key("decision file"))?;
    if journal::put_record(place, &key, text.as_bytes()) == smriti_core::WishAnswer::Done {
        Ok(())
    } else {
        Err(EngineError::Resolve(ResolveError::CannotWrite {
            what: "decision file",
        }))
    }
}

/// The error for a key that cannot be made: a bug, reported.
pub fn no_key(what: &'static str) -> EngineError {
    EngineError::Resolve(ResolveError::NoKey { what })
}
