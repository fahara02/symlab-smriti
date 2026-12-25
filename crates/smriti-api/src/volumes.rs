//! The worker's commands about removable volumes beyond attach and detach: a person labels a
//! blank volume, and the volume's custody (where it is, who keeps it, taken out and brought
//! back) is recorded and read, with its history.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::PlaceId;
use smriti_engine::{CheckIn, CheckOut, CustodyChange, Reason, VolumeChange, VolumeLogEntry};
use smriti_store::Recognition;

use crate::changes::reason_field;
use crate::error::ApiError;
use crate::fetch::path_is_valid;
use crate::ids::place_text;
use crate::reads::parse;
use crate::worker::{Meta, VolumeCommand, Worker};

#[derive(Deserialize)]
struct LabelBody {
    path: String,
    place: String,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct CheckOutBody {
    place: String,
    taken_by: String,
    to: String,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct CheckInBody {
    place: String,
    returned_by: String,
    location: String,
    condition: String,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct NoteBody {
    place: String,
    value: String,
    person: String,
    reason: String,
}

/// Who and why, both required.
fn reason_of(person: &str, reason: &str) -> Result<Reason, ApiError> {
    reason_field(reason)?;
    if person.is_empty() {
        return Err(ApiError::field("person", "required"));
    }
    Ok(Reason::new(person, reason))
}

/// One custody change as the API shows it.
fn change_json(change: &CustodyChange) -> Value {
    match change {
        CustodyChange::Location { location, .. } => {
            json!({ "kind": "location", "location": location })
        }
        CustodyChange::Custodian { person, .. } => {
            json!({ "kind": "custodian", "custodian": person })
        }
        CustodyChange::CheckOut { taken_by, to, .. } => {
            json!({ "kind": "check_out", "taken_by": taken_by, "to": to })
        }
        CustodyChange::CheckIn {
            returned_by,
            location,
            condition,
            ..
        } => json!({
            "kind": "check_in", "returned_by": returned_by, "location": location,
            "condition": condition }),
    }
}

/// One log entry as the API shows it; none for a change that is not about custody.
pub(crate) fn entry_json(entry: &VolumeLogEntry) -> Option<Value> {
    let VolumeChange::Custody(change) = &entry.change else {
        return None;
    };
    Some(
        json!({ "number": entry.number, "at_ms": entry.at_ms, "person": entry.who,
        "reason": entry.why, "change": change_json(change) }),
    )
}

impl Worker {
    /// Carries out one volume command.
    pub(crate) fn carry_volume(
        &mut self,
        command: VolumeCommand,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        match command {
            VolumeCommand::Label(body) => self.label_volume(body, meta),
            VolumeCommand::CheckOut(body) => self.check_out_volume(body, meta),
            VolumeCommand::CheckIn(body) => self.check_in_volume(body, meta),
            VolumeCommand::Location(body) => self.locate_volume(body, meta),
            VolumeCommand::Custodian(body) => self.keep_volume(body, meta),
            VolumeCommand::Custody(place) => self.volume_custody(&place),
        }
    }

    pub(crate) fn label_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: LabelBody = parse(body)?;
        let _reason = reason_of(&body.person, &body.reason)?;
        let path = PathBuf::from(&body.path);
        if !path_is_valid(&path) {
            return Err(ApiError::field("path", "an absolute path is needed"));
        }
        let place = self.known_place(&body.place)?;
        let _open = self.engine_for_change()?;
        let recognition = self.with_engine(|engine| engine.label_volume(&path, place))?;
        let attached = matches!(
            recognition,
            Recognition::Ours { .. } | Recognition::OursWithDifferences { .. }
        );
        if attached && !self.attached.contains(&place) {
            self.attached.push(place);
        }
        let data = json!({ "place": place_text(place), "labelled": true, "attached": attached,
            "person": body.person, "reason": body.reason });
        let _seq = self.emit("volume.labelled", data.clone(), Some(meta))?;
        Ok(data)
    }

    pub(crate) fn check_out_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: CheckOutBody = parse(body)?;
        let reason = reason_of(&body.person, &body.reason)?;
        let place = self.known_place(&body.place)?;
        let out = CheckOut {
            taken_by: body.taken_by,
            to: body.to,
        };
        let _open = self.engine_for_change()?;
        let entry = self.with_engine(|engine| engine.check_out_volume(place, out, &reason))?;
        self.custody_noted(place, &entry, meta)
    }

    pub(crate) fn check_in_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: CheckInBody = parse(body)?;
        let reason = reason_of(&body.person, &body.reason)?;
        let place = self.known_place(&body.place)?;
        let back = CheckIn {
            returned_by: body.returned_by,
            location: body.location,
            condition: body.condition,
        };
        let _open = self.engine_for_change()?;
        let entry = self.with_engine(|engine| engine.check_in_volume(place, back, &reason))?;
        self.custody_noted(place, &entry, meta)
    }

    pub(crate) fn locate_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: NoteBody = parse(body)?;
        let reason = reason_of(&body.person, &body.reason)?;
        let place = self.known_place(&body.place)?;
        let _open = self.engine_for_change()?;
        let entry =
            self.with_engine(|engine| engine.set_volume_location(place, &body.value, &reason))?;
        self.custody_noted(place, &entry, meta)
    }

    pub(crate) fn keep_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: NoteBody = parse(body)?;
        let reason = reason_of(&body.person, &body.reason)?;
        let place = self.known_place(&body.place)?;
        let _open = self.engine_for_change()?;
        let entry =
            self.with_engine(|engine| engine.set_volume_custodian(place, &body.value, &reason))?;
        self.custody_noted(place, &entry, meta)
    }

    /// The event of a custody change, and the volume's custody now.
    fn custody_noted(
        &mut self,
        place: PlaceId,
        entry: &VolumeLogEntry,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        let mut data = entry_json(entry).unwrap_or_else(|| json!({}));
        if let Some(fields) = data.as_object_mut() {
            let _earlier = fields.insert("place".to_owned(), json!(place_text(place)));
        }
        let _seq = self.emit("volume.custody", data, Some(meta))?;
        self.custody_json(place)
    }

    /// A volume's custody, whether it is attached now, and its history.
    pub(crate) fn custody_json(&mut self, place: PlaceId) -> Result<Value, ApiError> {
        let attached = self.attached.contains(&place);
        let engine = self.engine_for_change()?;
        let custody = engine.volume_custody(place);
        let history: Vec<Value> = engine
            .custody_history(place)
            .iter()
            .filter_map(entry_json)
            .collect();
        let checked_out = custody.checked_out.as_ref().map(|out| {
            json!({
            "taken_by": out.taken_by, "to": out.to, "reason": out.why, "at_ms": out.at_ms,
            "recorded_by": out.recorded_by })
        });
        Ok(json!({ "place": place_text(place), "attached": attached,
            "checked_in": custody.checked_out.is_none(), "location": custody.location,
            "custodian": custody.custodian, "checked_out": checked_out,
            "condition": custody.condition, "history": history }))
    }

    pub(crate) fn volume_custody(&mut self, place: &str) -> Result<Value, ApiError> {
        let place = self.known_place(place)?;
        self.custody_json(place)
    }
}
