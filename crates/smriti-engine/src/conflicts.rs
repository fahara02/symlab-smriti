//! Every place where the journals disagree, as plain data for a person: which record, what it
//! is about in words, and every place's reading side by side with its moment and the records
//! around it. The judgement is the core's merge rule, applied to every writer: readings of one
//! record that differ are a conflict; a record whose writer's record before it is missing
//! everywhere is a gap. After its first conflict a writer's later records cannot be judged and
//! are counted as held. The core stays the authority at opening.

use std::collections::BTreeMap;

use smriti_core::{Fact, Link, ObjectId, PlaceId, SealedRecord, TimeMs};
use smriti_store::{Place, sha256_bytes, to_hex};

use crate::decisions::{Choice, DecisionRecord, Decisions};
use crate::error::EngineError;
use crate::ids::Sha256Chain;
use crate::journal::{self, RecordName};
use crate::kinds::{ChoiceKind, ConflictKind, kind_of_difference};
use crate::words::{Names, describe};

/// One fact of a reading, in words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactView {
    /// What kind of fact: "correction of origin", "withdrawal", "check outcome", ...
    pub kind: &'static str,
    /// The object it is about, if any.
    pub object: Option<ObjectId>,
    /// The object's name, from its manifest at a place, if one could be read.
    pub name: Option<String>,
    /// The place it names, if any.
    pub place: Option<PlaceId>,
    /// The whole fact in one line.
    pub words: String,
}

/// One place's reading of the disputed record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingView {
    /// The place it was read from.
    pub place: PlaceId,
    /// Its SHA-256: readings with equal hashes are the same.
    pub sha256: [u8; 32],
    /// Its size in bytes.
    pub size: u64,
    /// Whether it is a sound, sealed record; an unsound one is never taken.
    pub sound: bool,
    /// When its writer wrote it, by the writer's clock (milliseconds since 1970).
    pub written_at: Option<TimeMs>,
    /// The number of the writer's record before it, as this reading says.
    pub previous: Option<u64>,
    /// Its facts, in words.
    pub facts: Vec<FactView>,
}

/// One open disagreement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// Its id: `c` and 12 hex digits of the SHA-256 of the record's number, its writer and its
    /// readings' hashes, so the same journals always give the same id.
    pub id: String,
    /// What kind; its choices are `kind.choices()`.
    pub kind: ConflictKind,
    /// The choice recommended, with what it names.
    pub recommended: Choice,
    /// The disputed record's number.
    pub number: u64,
    /// Its writer.
    pub writer: PlaceId,
    /// The writer's record before it that was taken, if any.
    pub before: Option<u64>,
    /// The writer's next record at any place, if any.
    pub after: Option<u64>,
    /// How many of the writer's later records wait behind it.
    pub held: u64,
    /// Every place's reading; none for a gap.
    pub readings: Vec<ReadingView>,
    /// The latest decision about it, if one was made and it is still open (deferred).
    pub decision: Option<DecisionRecord>,
}

/// A conflict with its readings' bytes, for planning a resolution.
pub(crate) struct Found {
    /// What a person sees.
    pub view: Conflict,
    /// Each reading as read.
    pub raw: Vec<Raw>,
    /// Every record of the journals by name, with the positions of the places holding it.
    pub holdings: BTreeMap<RecordName, Vec<usize>>,
}

/// The id of a conflict: a hash of the record's number, its writer and its readings' hashes
/// (sorted), so the same journals always give the same id.
pub fn conflict_id(number: u64, writer: PlaceId, reading_hashes: &[[u8; 32]]) -> String {
    let mut hashes = reading_hashes.to_vec();
    hashes.sort_unstable();
    let mut seed = number.to_le_bytes().to_vec();
    seed.extend_from_slice(&writer.0);
    for hash in &hashes {
        seed.extend_from_slice(hash);
    }
    let hex = to_hex(&sha256_bytes(&seed));
    format!("c{}", hex.get(..12).unwrap_or(&hex))
}

/// How one writer's chain stands while the journals are read in order.
#[derive(Clone, Copy, Debug, Default)]
struct ChainState {
    last: Option<Link>,
    stopped: bool,
}

/// What one record's readings give, by the core's rule.
enum Judged {
    /// Taken; true when a place's reading was left out as damaged.
    Taken(Link, bool),
    Skipped,
    Differ,
    ChainBreak,
    Gap(u64),
}

/// One reading as read: the place's position, its bytes, and the record if sound.
pub(crate) type Raw = (usize, Vec<u8>, Option<SealedRecord>);

/// Every open disagreement in the journals at `places`, in the order of the merge.
pub(crate) fn find(
    places: &[&dyn Place],
    decisions: &Decisions,
) -> Result<Vec<Found>, EngineError> {
    let holdings = journal::holdings(places).map_err(EngineError::Journal)?;
    let mut chains: BTreeMap<[u8; 16], ChainState> = BTreeMap::new();
    let mut found: Vec<Found> = Vec::new();
    let mut names = Names::default();
    for ((number, writer), holders) in &holdings {
        let state = chains.entry(*writer).or_default();
        if state.stopped {
            continue;
        }
        let before = state.last.map(|link| link.number.0);
        let writer = PlaceId(*writer);
        let Some((kind, number, raw)) =
            judge_record((places, &holdings), state, (*number, writer), holders)
        else {
            continue;
        };
        state.stopped |= kind.blocks_opening();
        // A damaged record that a later one turns out to depend on is listed once, as blocking.
        found.retain(|earlier| (earlier.view.number, earlier.view.writer) != (number, writer));
        let context = Context {
            places,
            holdings: &holdings,
            decisions,
            before,
        };
        let view = context.view((kind, number, writer), &raw, &mut names);
        found.push(Found {
            view,
            raw,
            holdings: BTreeMap::new(),
        });
    }
    for conflict in &mut found {
        conflict.holdings.clone_from(&holdings);
    }
    Ok(found)
}

/// Judges one record by the core's rule, moving its writer's chain on when it is taken; the
/// conflict it is, if any, with the record it names and that record's readings.
fn judge_record(
    (places, holdings): (&[&dyn Place], &BTreeMap<RecordName, Vec<usize>>),
    state: &mut ChainState,
    (number, writer): (u64, PlaceId),
    holders: &[usize],
) -> Option<(ConflictKind, u64, Vec<Raw>)> {
    let raw = read_all(places, (number, writer), holders);
    match judge(state.last, &raw) {
        Judged::Taken(link, damaged) => {
            state.last = Some(link);
            damaged.then_some((ConflictKind::DamagedReading, number, raw))
        }
        Judged::Skipped if raw.is_empty() => None,
        Judged::Skipped => Some((ConflictKind::DamagedTail, number, raw)),
        Judged::Differ => Some((kind_of_difference(&sound_facts(&raw)), number, raw)),
        Judged::ChainBreak => Some((ConflictKind::ChainBreak, number, raw)),
        Judged::Gap(missing) => Some(match holdings.get(&(missing, writer.0)) {
            Some(holders) => (
                ConflictKind::DamagedEverywhere,
                missing,
                read_all(places, (missing, writer), holders),
            ),
            None => (ConflictKind::Gap, missing, Vec::new()),
        }),
    }
}

/// The facts of each sound reading.
fn sound_facts(raw: &[Raw]) -> Vec<&[Fact]> {
    raw.iter()
        .filter_map(|(_, _, sealed)| sealed.as_ref())
        .map(|sealed| sealed.record.facts.as_slice())
        .collect()
}

/// Every reading of one record.
fn read_all(
    places: &[&dyn Place],
    (number, writer): (u64, PlaceId),
    holders: &[usize],
) -> Vec<Raw> {
    let Ok(key) = journal::record_key(smriti_core::RecordNo(number), writer) else {
        return Vec::new();
    };
    holders
        .iter()
        .filter_map(|position| {
            let bytes = journal::read_record(*places.get(*position)?, &key)?;
            let sealed = SealedRecord::from_bytes(&bytes, &Sha256Chain)
                .ok()
                .filter(|sealed| {
                    (sealed.record.number.0, sealed.record.writer) == (number, writer)
                });
            Some((*position, bytes, sealed))
        })
        .collect()
}

/// The core's merge rule for one record's readings, after the writer's last record `last`.
fn judge(last: Option<Link>, raw: &[Raw]) -> Judged {
    let sound: Vec<&SealedRecord> = raw
        .iter()
        .filter_map(|(_, _, sealed)| sealed.as_ref())
        .collect();
    let Some(first) = sound.first() else {
        return Judged::Skipped;
    };
    if sound.iter().any(|reading| reading.hash != first.hash) {
        return Judged::Differ;
    }
    let damaged = sound.len() < raw.len();
    match (first.record.previous, last) {
        (previous, last) if previous == last => Judged::Taken(first.link(), damaged),
        (Some(previous), None) => Judged::Gap(previous.number.0),
        (Some(previous), Some(last)) if previous.number > last.number => {
            Judged::Gap(previous.number.0)
        }
        (Some(_) | None, Some(_)) | (None, None) => Judged::ChainBreak,
    }
}

/// What a conflict's view is made from.
struct Context<'a> {
    places: &'a [&'a dyn Place],
    holdings: &'a BTreeMap<RecordName, Vec<usize>>,
    decisions: &'a Decisions,
    before: Option<u64>,
}

impl Context<'_> {
    fn view(
        &self,
        (kind, number, writer): (ConflictKind, u64, PlaceId),
        raw: &[Raw],
        names: &mut Names,
    ) -> Conflict {
        let later: Vec<u64> = self
            .holdings
            .keys()
            .filter(|(at, by)| *by == writer.0 && *at > number)
            .map(|(at, _)| *at)
            .collect();
        let readings: Vec<ReadingView> = raw
            .iter()
            .map(|reading| self.reading(reading, names))
            .collect();
        let hashes: Vec<[u8; 32]> = readings.iter().map(|reading| reading.sha256).collect();
        let id = conflict_id(number, writer, &hashes);
        Conflict {
            decision: self.decisions.latest(&id).cloned(),
            recommended: self.recommend(kind, raw, (later.first().copied(), writer)),
            id,
            kind,
            number,
            writer,
            before: self.before,
            after: later.first().copied(),
            held: u64::try_from(later.len()).unwrap_or(u64::MAX),
            readings,
        }
    }

    /// The recommended choice, with the place it names.
    fn recommend(
        &self,
        kind: ConflictKind,
        raw: &[Raw],
        (next, writer): (Option<u64>, PlaceId),
    ) -> Choice {
        match kind.recommended() {
            ChoiceKind::KeepBoth => Choice::KeepBoth,
            ChoiceKind::ResumeAsNewWriter => Choice::ResumeAsNewWriter,
            ChoiceKind::Defer | ChoiceKind::RestoreFromPlace => Choice::Defer,
            ChoiceKind::KeepReading => {
                let position = best_reading(kind, raw, self.next_previous(next, writer));
                let place = position
                    .and_then(|position| self.places.get(position))
                    .map_or(PlaceId::default(), |place| PlaceId(place.id().0));
                Choice::KeepReading(place)
            }
        }
    }

    /// The link the writer's next record names as its previous one, where it can be read.
    fn next_previous(&self, next: Option<u64>, writer: PlaceId) -> Option<Link> {
        let next = next?;
        let holders = self.holdings.get(&(next, writer.0))?;
        let raw = read_all(self.places, (next, writer), holders);
        raw.iter()
            .find_map(|(_, _, sealed)| sealed.as_ref()?.record.previous)
    }

    fn reading(&self, (position, bytes, sealed): &Raw, names: &mut Names) -> ReadingView {
        let place = self
            .places
            .get(*position)
            .map_or(PlaceId::default(), |place| PlaceId(place.id().0));
        let facts = sealed
            .iter()
            .flat_map(|sealed| sealed.record.facts.iter())
            .map(|fact| describe(fact, self.places, names))
            .collect();
        ReadingView {
            place,
            sha256: sha256_bytes(bytes),
            size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            sound: sealed.is_some(),
            written_at: sealed.as_ref().map(|sealed| sealed.record.at),
            previous: sealed
                .as_ref()
                .and_then(|sealed| sealed.record.previous)
                .map(|link| link.number.0),
            facts,
        }
    }
}

/// The sound reading to keep: the one the writer's next record follows; else, for a removal
/// against something else, the one with the fewest removals (a copy thought present is checked
/// again; one thought removed is not); else the earliest written.
fn best_reading(kind: ConflictKind, raw: &[Raw], next_previous: Option<Link>) -> Option<usize> {
    let sound: Vec<(usize, &SealedRecord)> = raw
        .iter()
        .filter_map(|(position, _, sealed)| Some((*position, sealed.as_ref()?)))
        .collect();
    if let Some((position, _)) = sound
        .iter()
        .find(|(_, sealed)| Some(sealed.link()) == next_previous)
    {
        return Some(*position);
    }
    let removals = |sealed: &SealedRecord| {
        let removing = sealed
            .record
            .facts
            .iter()
            .filter(|fact| matches!(fact, Fact::Removed { .. } | Fact::Witnessed { .. }));
        if kind == ConflictKind::RemovalAgainstOther {
            removing.count()
        } else {
            0
        }
    };
    sound
        .iter()
        .min_by_key(|(position, sealed)| (removals(sealed), sealed.record.at, *position))
        .map(|(position, _)| *position)
}
