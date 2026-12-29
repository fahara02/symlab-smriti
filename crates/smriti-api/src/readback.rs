//! Verify-only read-back: every copy the index lists at one place is read and hashed, and the
//! result (checked at; ok, missing or damaged) is kept in the daemon's own folder, never on a
//! place and never in the journal (the journal lives on the places). Nothing is repaired and
//! nothing is written to any place, so it is allowed in read-only mode; a damaged copy is
//! reported and its repair waits until a person turns writing on.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use smriti_core::{CopyState, ObjectId, PlaceId};
use smriti_layout::{LayoutError, native};
use smriti_store::PlaceError;

use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::ids::{object_text, place_text};
use crate::reads::parse;
use crate::worker::{Meta, Worker};

/// The file of the last read-back results, in the API's own folder.
const READBACK_FILE: &str = "readback.json";

#[derive(Deserialize)]
struct ReadbackBody {
    place: String,
    person: String,
}

/// The last read-back of one copy.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Seen {
    checked_ms: u64,
    result: String,
}

/// What one copy's read and hash found.
fn result_of(
    read: Result<(u64, smriti_layout::ObjectId), LayoutError>,
    object: ObjectId,
) -> &'static str {
    match read {
        Ok((_, found)) if found.0 == object.0 => "ok",
        Ok(_) | Err(LayoutError::Mismatch(_) | LayoutError::IdentityMismatch { .. }) => "damaged",
        Err(LayoutError::Place(PlaceError::NotFound(_))) => "missing",
        Err(_) => "unreadable",
    }
}

impl Worker {
    fn readback_path(&self) -> PathBuf {
        self.shared.config.api_folder().join(READBACK_FILE)
    }

    /// The kept results: place, then object, to the last read-back.
    fn readback_results(&self) -> BTreeMap<String, BTreeMap<String, Seen>> {
        fs::read(self.readback_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// `POST /v1/readback`: reads and hashes every copy at `place` the index lists.
    pub(crate) fn readback(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: ReadbackBody = parse(body)?;
        if body.person.trim().is_empty() {
            return Err(ApiError::field("person", "required"));
        }
        let place = self.known_place(&body.place)?;
        let found = self.read_place(place)?;
        let now = now_ms();
        let mut kept = self.readback_results();
        let row = kept.entry(place_text(place)).or_default();
        let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
        let mut not_ok = Vec::new();
        for (object, result) in &found {
            let count = counts.entry(result).or_insert(0);
            *count = count.saturating_add(1);
            if *result != "ok" {
                not_ok.push(json!({ "object": object_text(*object), "result": result }));
            }
            let seen = Seen {
                checked_ms: now,
                result: (*result).to_owned(),
            };
            let _earlier = row.insert(object_text(*object), seen);
        }
        let bytes = serde_json::to_vec(&kept)
            .map_err(|error| ApiError::new(Code::Internal, error.to_string()))?;
        let path = self.readback_path();
        let temporary = path.with_extension("json.new");
        fs::write(&temporary, bytes)
            .and_then(|()| fs::rename(&temporary, &path))
            .map_err(crate::changes::file_error)?;
        let data = json!({ "place": place_text(place), "person": body.person, "checked_ms": now,
            "copies": found.len(), "counts": counts, "not_ok": not_ok });
        let _seq = self.emit("readback.finished", data.clone(), Some(meta))?;
        Ok(data)
    }

    /// Every copy the index lists at `place` (not removed), with what reading it found.
    fn read_place(&mut self, place: PlaceId) -> Result<Vec<(ObjectId, &'static str)>, ApiError> {
        let engine = self.engine()?;
        let folder = engine
            .copies(place)
            .ok_or_else(|| ApiError::new(Code::UnknownPlace, "not a folder place open now"))?;
        let mut found = Vec::new();
        for object in engine.index().objects() {
            let Ok(Some(record)) = engine.record(object) else {
                continue;
            };
            let listed = record
                .copies
                .iter()
                .any(|copy| copy.place == place && !matches!(copy.state, CopyState::Removed));
            if !listed {
                continue;
            }
            let id = smriti_layout::ObjectId(object.0);
            let read = native::content_key(&id).and_then(|key| native::hash_at(folder, &key));
            found.push((object, result_of(read, object)));
        }
        Ok(found)
    }

    /// `GET /v1/readback?place=`: the last read-back of every copy at the place.
    pub(crate) fn readback_seen(&mut self, place: &str) -> Result<Value, ApiError> {
        let place = self.known_place(place)?;
        let kept = self.readback_results();
        let rows: Vec<Value> = kept
            .get(&place_text(place))
            .into_iter()
            .flatten()
            .map(|(object, seen)| {
                json!({
                    "object": object,
                    "checked_ms": seen.checked_ms,
                    "result": seen.result,
                })
            })
            .collect();
        Ok(json!({ "place": place_text(place), "copies": rows }))
    }
}
