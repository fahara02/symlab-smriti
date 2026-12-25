//! The engine's hook for the drill: it draws from the index, restores from every place of the
//! engine (and any other place given, such as an external store or an object store), takes the
//! journal's head, signs the record, and keeps it at every place of the engine beside the
//! journal: one create-only file per drill under `drills/`, named by its start and its hash, so
//! it travels with every copy of the archive as the journal does.

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;

use smriti_store::{Key, Place, PlaceError, Prefix, sha256_bytes, to_hex};

use super::{DrillKey, DrillPlan, DrillRecord, DrillSource, JournalHead, Selection};
use super::{run_drill, sign_record};
use crate::clock::HostClock;
use crate::engine::{Engine, Spot};
use crate::error::EngineError;
use crate::ids::layout_object;

/// The folder of drill records at every place.
pub const DRILL_FOLDER: &str = "drills";
/// The longest drill record read back.
const RECORD_BYTES_MAX: u64 = 16_777_216;

/// What the engine is asked to drill.
pub struct DrillRequest<'a> {
    /// Which objects.
    pub selection: Selection,
    /// A folder outside every place for the restored bytes.
    pub scratch: &'a Path,
    /// The key that signs the record.
    pub key: &'a DrillKey,
    /// Places beyond the engine's own to restore from (external, object store).
    pub extra: Vec<DrillSource<'a>>,
    /// The clock that times the drill.
    pub clock: &'a dyn HostClock,
}

/// A signed drill record and where it was kept.
#[derive(Clone, Debug)]
pub struct SignedDrill {
    /// The record.
    pub record: DrillRecord,
    /// Its signed bytes, as kept.
    pub bytes: Vec<u8>,
    /// The key it was kept under at every place of the engine.
    pub key: Key,
}

impl Engine {
    /// Runs a restore drill and keeps its signed record at every place of the engine.
    pub fn drill(&self, request: DrillRequest<'_>) -> Result<SignedDrill, EngineError> {
        let mut sources: Vec<DrillSource<'_>> = self
            .spots
            .iter()
            .filter_map(Spot::place)
            .map(|place| DrillSource { place })
            .collect();
        sources.extend(request.extra.iter().copied());
        let journal_head = self.core.archive.head().map(|link| JournalHead {
            number: link.number.0,
            hash: link.hash.0,
        });
        let plan = DrillPlan {
            selection: request.selection.clone(),
            sources,
            scratch: request.scratch,
            journal_head,
            clock: request.clock,
        };
        let candidates = self.core.index.objects().map(layout_object);
        let record = run_drill(&plan, candidates);
        let bytes = sign_record(&record, request.key);
        let key = keep_everywhere(self, &record, &bytes)?;
        Ok(SignedDrill { record, bytes, key })
    }
}

/// Keeps the signed record at every place of the engine; answers its key.
pub(super) fn keep_everywhere(
    engine: &Engine,
    record: &DrillRecord,
    bytes: &[u8],
) -> Result<Key, EngineError> {
    let key = record_key(record, bytes).map_err(|problem| EngineError::Journal(problem.into()))?;
    // A removable volume that is away gets the record when the journal reaches it; only the
    // places at hand keep it now.
    for spot in &engine.spots {
        let Some(place) = spot.place() else {
            continue;
        };
        keep(place, &key, bytes).map_err(|error| EngineError::Place {
            place: spot.spec.id,
            error,
        })?;
    }
    Ok(key)
}

fn record_key(record: &DrillRecord, bytes: &[u8]) -> Result<Key, smriti_store::KeyProblem> {
    let digest = to_hex(&sha256_bytes(bytes));
    let short = digest.get(..16).unwrap_or(&digest);
    Key::new(&format!(
        "{DRILL_FOLDER}/{:020}-{short}.drill",
        record.started_ms
    ))
}

/// Writes the record create-only; the same bytes already there are fine.
fn keep(place: &dyn Place, key: &Key, bytes: &[u8]) -> Result<(), PlaceError> {
    match place.put_new(key, &mut &bytes[..]) {
        Ok(_)
        | Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Every drill record kept at `place`, oldest first, as signed bytes.
pub fn read_drill_records(place: &dyn Place) -> Result<Vec<Vec<u8>>, PlaceError> {
    let prefix = Prefix::new(DRILL_FOLDER)?;
    let mut keys = Vec::new();
    let _end = place.list(&prefix, &mut |listed| {
        keys.push(listed.key);
        ControlFlow::Continue(())
    })?;
    let mut records = Vec::new();
    for key in keys {
        let mut bytes = Vec::new();
        let _count = place
            .get(&key)?
            .take(RECORD_BYTES_MAX)
            .read_to_end(&mut bytes)
            .map_err(PlaceError::io("read drill record"))?;
        records.push(bytes);
    }
    Ok(records)
}
