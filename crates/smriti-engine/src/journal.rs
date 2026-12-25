//! The journal at a place: one create-only file per record,
//! `journal/<number / 1000>/<number>-<writer>.rec`, numbers padded so that the listing's byte
//! order is the merge order (number, then writer). A record is appended by `put_new`, so it is
//! durable when the place answers, and never replaced: the same bytes again are done, other
//! bytes are a conflict.

use std::collections::BTreeMap;
use std::io::Read;
use std::ops::ControlFlow;

use std::time::Duration;

use smriti_core::{
    Candidate, Decode, Decoder, MergeInput, PlaceId, RecordNo, SealedRecord, WishAnswer,
    WishFailure,
};
use smriti_store::{Key, KeyProblem, Listed, Place, PlaceError, Prefix, sha256_bytes, to_hex};

use crate::copies::failure_of;
use crate::decisions::no_key;
use crate::error::{EngineError, ResolveError};
use crate::ids::Sha256Chain;

/// The folder of the journal at every place.
pub const JOURNAL_FOLDER: &str = "journal";
/// The folder records are moved to, kept, when they are set aside.
pub const JOURNAL_ASIDE_FOLDER: &str = "journal-aside";
/// How long the removal of a record already copied aside may take.
const ASIDE_REMOVAL_MS: u64 = 60_000;
/// Records per folder of the journal, so no folder outgrows a listing's bound.
const RECORDS_PER_FOLDER: u64 = 1_000;
/// The suffix of a record's file.
const RECORD_SUFFIX: &str = ".rec";
/// The longest record read back, in bytes: far above a full batch of facts.
const RECORD_BYTES_MAX: u64 = 16_777_216;

/// (record number, writer), the order of the merge.
pub type RecordName = (u64, [u8; 16]);

/// The key of record `number` by `writer`.
pub fn record_key(number: RecordNo, writer: PlaceId) -> Result<Key, KeyProblem> {
    let folder = number.0.checked_div(RECORDS_PER_FOLDER).unwrap_or(0);
    let writer = to_hex(&writer.0);
    Key::new(&format!(
        "{JOURNAL_FOLDER}/{folder:012}/{:020}-{writer}{RECORD_SUFFIX}",
        number.0
    ))
}

/// The (number, writer) a record's key names.
pub(crate) fn parse_key(key: &Key) -> Option<RecordName> {
    let name = key.components().last()?;
    let (number, writer) = name.strip_suffix(RECORD_SUFFIX)?.split_once('-')?;
    let number = number.parse::<u64>().ok()?;
    let writer = smriti_store::PlaceId::from_hex(writer)?;
    Some((number, writer.0))
}

/// The (number, writer) a record's bytes claim, from its first fields only.
fn header(bytes: &[u8]) -> Option<(RecordNo, PlaceId)> {
    let mut input = Decoder::new(bytes);
    input.version().ok()?;
    let number = RecordNo::decode(&mut input).ok()?;
    let writer = PlaceId::decode(&mut input).ok()?;
    Some((number, writer))
}

/// Appends a sealed record at `place`; done if the place holds the same bytes already. A
/// damaged file under the record's name (not a sound record) is moved to `journal-aside/`, kept,
/// and the record written in its place; a sound record with other bytes is a conflict.
pub fn append(place: &dyn Place, bytes: &[u8]) -> WishAnswer {
    let Some(key) = header(bytes).and_then(|(number, writer)| record_key(number, writer).ok())
    else {
        return WishAnswer::Failed(WishFailure::Io);
    };
    let answer = put_record(place, &key, bytes);
    if answer != WishAnswer::Failed(WishFailure::JournalConflict) {
        return answer;
    }
    let damaged = read_record(place, &key)
        .is_some_and(|existing| SealedRecord::from_bytes(&existing, &Sha256Chain).is_err());
    if !damaged || set_aside(place, &key).is_err() {
        return answer;
    }
    put_record(place, &key, bytes)
}

/// Copies a record file to `journal-aside/<record>/<sha256>`, then removes it.
pub(crate) fn set_aside(place: &dyn Place, key: &Key) -> Result<(), EngineError> {
    let Some(bytes) = read_record(place, key) else {
        return Ok(());
    };
    let name = key.components().last().unwrap_or_default();
    let aside = Key::new(&format!(
        "{JOURNAL_ASIDE_FOLDER}/{name}/{}",
        to_hex(&sha256_bytes(&bytes))
    ))
    .map_err(|_key| no_key("aside copy"))?;
    if put_record(place, &aside, &bytes) != WishAnswer::Done {
        return Err(EngineError::Resolve(ResolveError::CannotWrite {
            what: "aside copy",
        }));
    }
    let before = place.now().plus(Duration::from_millis(ASIDE_REMOVAL_MS));
    let _removed = place.remove(key, before).map_err(EngineError::Journal)?;
    Ok(())
}

/// Creates a record's file; the same bytes there already are done, other bytes a conflict.
pub(crate) fn put_record(place: &dyn Place, key: &Key, bytes: &[u8]) -> WishAnswer {
    let mut reader = bytes;
    match place.put_new(key, &mut reader) {
        Ok(_)
        | Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => WishAnswer::Done,
        Err(PlaceError::Exists {
            same_bytes: false, ..
        }) => WishAnswer::Failed(WishFailure::JournalConflict),
        Err(error) => WishAnswer::Failed(failure_of(&error)),
    }
}

/// Every record at `places`, by (number, writer), with the positions of the places holding it.
/// Holds the names only, never the records.
pub fn holdings(places: &[&dyn Place]) -> Result<BTreeMap<RecordName, Vec<usize>>, PlaceError> {
    let prefix = Prefix::new(JOURNAL_FOLDER).map_err(PlaceError::InvalidKey)?;
    let mut found: BTreeMap<RecordName, Vec<usize>> = BTreeMap::new();
    for (position, place) in places.iter().enumerate() {
        let _end = place.list(&prefix, &mut |listed: Listed| {
            if let Some(name) = parse_key(&listed.key) {
                found.entry(name).or_default().push(position);
            }
            ControlFlow::Continue(())
        })?;
    }
    Ok(found)
}

/// Calls `take` with every round of the merge, in order: each record with its reading from
/// every place that holds it, until `take` stops. One record's readings are in memory at a
/// time. A reading that cannot be read is left out; the core judges the rest.
pub fn for_each_round(
    places: &[&dyn Place],
    take: &mut dyn FnMut(MergeInput) -> ControlFlow<()>,
) -> Result<(), PlaceError> {
    for ((number, writer), holders) in holdings(places)? {
        let candidates = readings(places, (number, PlaceId(writer)), &holders);
        let round = MergeInput::Round {
            number: RecordNo(number),
            writer: PlaceId(writer),
            candidates,
        };
        if take(round).is_break() {
            break;
        }
    }
    Ok(())
}

/// The readings of one record from the places at `holders`.
fn readings(places: &[&dyn Place], name: (u64, PlaceId), holders: &[usize]) -> Vec<Candidate> {
    let Ok(key) = record_key(RecordNo(name.0), name.1) else {
        return Vec::new();
    };
    holders
        .iter()
        .filter_map(|position| places.get(*position))
        .filter_map(|place| {
            let bytes = read_record(*place, &key)?;
            Some(Candidate {
                place: PlaceId(place.id().0),
                bytes,
            })
        })
        .collect()
}

/// A record's bytes, if they can be read and are not longer than any record.
pub(crate) fn read_record(place: &dyn Place, key: &Key) -> Option<Vec<u8>> {
    let reader = place.get(key).ok()?;
    let mut bytes = Vec::new();
    let _count = reader
        .take(RECORD_BYTES_MAX.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    (length <= RECORD_BYTES_MAX).then_some(bytes)
}

/// Brings `target`'s journal up to record `through`, copying the records it lacks from
/// `sources`.
pub fn ship(sources: &[&dyn Place], target: &dyn Place, through: u64) -> WishAnswer {
    let Ok(prefix) = Prefix::new(JOURNAL_FOLDER) else {
        return WishAnswer::Failed(WishFailure::Io);
    };
    let mut answer = WishAnswer::Done;
    for source in sources {
        let listed = source.list(&prefix, &mut |listed: Listed| {
            answer = ship_one(*source, target, &listed.key, through);
            if answer == WishAnswer::Done {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(())
            }
        });
        if listed.is_err() {
            return WishAnswer::Failed(WishFailure::Io);
        }
        if answer != WishAnswer::Done {
            return answer;
        }
    }
    answer
}

/// Copies one record from `source` to `target` if it is wanted there and missing.
fn ship_one(source: &dyn Place, target: &dyn Place, key: &Key, through: u64) -> WishAnswer {
    let wanted = parse_key(key).is_some_and(|(number, _writer)| number <= through);
    if !wanted {
        return WishAnswer::Done;
    }
    match target.head(key) {
        Ok(_present) => return WishAnswer::Done,
        Err(PlaceError::NotFound(_)) => {}
        Err(error) => return WishAnswer::Failed(failure_of(&error)),
    }
    match read_record(source, key) {
        Some(bytes) => put_record(target, key, &bytes),
        None => WishAnswer::Failed(WishFailure::Io),
    }
}
