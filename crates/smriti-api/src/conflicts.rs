//! Conflicts of the journals on the wire: listing, previewing and resolving them with the
//! engine's own functions, which work on the configuration whether or not the archive opens.
//! After a resolution that changed something, the worker opens the archive again.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_engine::{
    Choice, ChoiceKind, Conflict, ConflictKind, Decider, DecisionRecord, EngineError, FactView,
    Preview, ReadingView, RecordRef, ResolveError, conflicts, preview, resolve,
};

use crate::changes::allowed_path;
use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::ids::{hex, object_text, parse_place, place_text};
use crate::reads::parse;
use crate::worker::{Meta, Worker};

#[derive(Deserialize)]
struct ChoiceBody {
    kind: String,
    place: Option<String>,
    path: Option<String>,
}

#[derive(Deserialize)]
struct PreviewBody {
    conflict: String,
    choice: ChoiceBody,
}

#[derive(Deserialize)]
struct ResolveBody {
    conflict: String,
    choice: ChoiceBody,
    person: String,
    reason: String,
}

/// The wire form of a kind.
pub fn kind_name(kind: ConflictKind) -> &'static str {
    match kind {
        ConflictKind::CorrectionsDiffer => "corrections_differ",
        ConflictKind::CorrectionAgainstCorrection => "correction_against_correction",
        ConflictKind::WithdrawalAgainstLink => "withdrawal_against_link",
        ConflictKind::RemovalAgainstOther => "removal_against_other",
        ConflictKind::ObservationsDiffer => "observations_differ",
        ConflictKind::ChainBreak => "chain_break",
        ConflictKind::Gap => "gap",
        ConflictKind::DamagedEverywhere => "damaged_everywhere",
        ConflictKind::DamagedTail => "damaged_tail",
        ConflictKind::DamagedReading => "damaged_reading",
    }
}

/// The wire form of a choice kind.
pub fn choice_kind_name(kind: ChoiceKind) -> &'static str {
    match kind {
        ChoiceKind::KeepReading => "keep_reading",
        ChoiceKind::KeepBoth => "keep_both",
        ChoiceKind::ResumeAsNewWriter => "resume_as_new_writer",
        ChoiceKind::Defer => "defer",
        ChoiceKind::RestoreFromPlace => "restore_from_place",
    }
}

fn choice_names(kinds: &[ChoiceKind]) -> Vec<&'static str> {
    kinds.iter().copied().map(choice_kind_name).collect()
}

/// A choice as answered.
fn choice_json(choice: &Choice) -> Value {
    match choice {
        Choice::KeepReading(place) => {
            json!({ "kind": "keep_reading", "place": place_text(*place) })
        }
        Choice::KeepBoth => json!({ "kind": "keep_both" }),
        Choice::ResumeAsNewWriter => json!({ "kind": "resume_as_new_writer" }),
        Choice::Defer => json!({ "kind": "defer" }),
        Choice::RestoreFromPlace(path) => {
            json!({ "kind": "restore_from_place", "path": path.display().to_string() })
        }
    }
}

fn fact_json(fact: &FactView) -> Value {
    json!({ "kind": fact.kind, "object": fact.object.map(object_text), "name": fact.name,
        "place": fact.place.map(place_text), "words": fact.words })
}

fn reading_json(reading: &ReadingView) -> Value {
    let facts: Vec<Value> = reading.facts.iter().map(fact_json).collect();
    json!({ "place": place_text(reading.place), "sha256": hex(&reading.sha256),
        "size": reading.size, "sound": reading.sound,
        "written_at": reading.written_at.map(|at| at.0), "previous": reading.previous,
        "facts": facts })
}

fn decision_json(decision: &DecisionRecord) -> Value {
    json!({ "seq": decision.seq, "choice": choice_kind_name(decision.choice),
        "place": decision.place.map(place_text), "person": decision.by,
        "reason": decision.note, "at_ms": decision.at_ms,
        "new_writer": decision.new_writer.map(place_text) })
}

/// A conflict as answered.
pub fn conflict_json(conflict: &Conflict) -> Value {
    let readings: Vec<Value> = conflict.readings.iter().map(reading_json).collect();
    json!({
        "id": conflict.id,
        "kind": kind_name(conflict.kind),
        "words": conflict.kind.words(),
        "blocks_opening": conflict.kind.blocks_opening(),
        "choices": choice_names(conflict.kind.choices()),
        "recommended": choice_json(&conflict.recommended),
        "number": conflict.number,
        "writer": place_text(conflict.writer),
        "before": conflict.before,
        "after": conflict.after,
        "held": conflict.held,
        "readings": readings,
        "decision": conflict.decision.as_ref().map(decision_json),
    })
}

fn record_ref_json(record: &RecordRef) -> Value {
    json!({ "place": place_text(record.place), "number": record.number,
        "writer": place_text(record.writer) })
}

fn preview_json(preview: &Preview) -> Value {
    let refs = |records: &[RecordRef]| records.iter().map(record_ref_json).collect::<Vec<_>>();
    let replayed: Vec<Value> = preview.replayed.iter().map(fact_json).collect();
    let objects: Vec<String> = preview
        .objects_affected
        .iter()
        .copied()
        .map(object_text)
        .collect();
    json!({
        "conflict": preview.conflict,
        "choice": choice_json(&preview.choice),
        "written": refs(&preview.written),
        "set_aside": refs(&preview.set_aside),
        "left_out": preview.left_out,
        "replayed": replayed,
        "objects_affected": objects,
        "new_writer": preview.new_writer.map(place_text),
        "chain_follows": preview.chain_follows,
    })
}

/// The answer for an error of the engine's conflict functions.
fn conflict_error(error: EngineError) -> ApiError {
    let EngineError::Resolve(error) = error else {
        return ApiError::new(Code::Internal, error.to_string());
    };
    let message = error.to_string();
    let (code, details) = match error {
        ResolveError::NoSuchConflict { open, .. } => {
            (Code::NoSuchConflict, json!({ "open": open }))
        }
        ResolveError::ChoiceNotAllowed { allowed, .. } => (
            Code::ConflictChoiceNotAllowed,
            json!({ "allowed": choice_names(&allowed) }),
        ),
        ResolveError::NotOnlyCorrections { .. } => (Code::NotOnlyCorrections, json!({})),
        ResolveError::NoSoundReading { sound_at, .. } => {
            let sound_at: Vec<String> = sound_at.into_iter().map(place_text).collect();
            (Code::NoSoundReading, json!({ "sound_at": sound_at }))
        }
        ResolveError::RestoreSourceUnfit { .. } => (Code::RestoreSourceUnfit, json!({})),
        ResolveError::NoDecider => (Code::BadRequest, json!({ "field": "person" })),
        ResolveError::AlreadyResolved { choice, by, .. } => (
            Code::AlreadyResolved,
            json!({ "choice": choice_kind_name(choice), "person": by }),
        ),
        ResolveError::CannotWrite { .. } | ResolveError::NoKey { .. } => {
            (Code::Internal, json!({}))
        }
        _ => (Code::Internal, json!({})),
    };
    ApiError::new(code, message).with(details)
}

impl Worker {
    /// The choice a body names.
    fn choice_of(&self, body: ChoiceBody) -> Result<Choice, ApiError> {
        let place = || {
            let text = body.place.as_deref().unwrap_or_default();
            parse_place(text).ok_or_else(|| ApiError::field("choice.place", "a place id is needed"))
        };
        match body.kind.as_str() {
            "keep_reading" => Ok(Choice::KeepReading(place()?)),
            "keep_both" => Ok(Choice::KeepBoth),
            "resume_as_new_writer" => Ok(Choice::ResumeAsNewWriter),
            "defer" => Ok(Choice::Defer),
            "restore_from_place" => {
                let text = body.path.as_deref().unwrap_or_default();
                let roots = &self.shared.config.offer_roots;
                let path: PathBuf = allowed_path(text, "choice.path", roots)?;
                Ok(Choice::RestoreFromPlace(path))
            }
            _ => Err(ApiError::field(
                "choice.kind",
                "not one of the choice kinds",
            )),
        }
    }

    pub(crate) fn list_conflicts(&self) -> Result<Value, ApiError> {
        let listed = conflicts(&self.engine_config()).map_err(conflict_error)?;
        let listed: Vec<Value> = listed.iter().map(conflict_json).collect();
        Ok(json!({ "conflicts": listed }))
    }

    pub(crate) fn preview_conflict(&self, body: Value) -> Result<Value, ApiError> {
        let body: PreviewBody = parse(body)?;
        let choice = self.choice_of(body.choice)?;
        let shown = preview(&self.engine_config(), &body.conflict, &choice);
        Ok(preview_json(&shown.map_err(conflict_error)?))
    }

    pub(crate) fn resolve_conflict(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: ResolveBody = parse(body)?;
        if body.person.trim().is_empty() || body.reason.trim().is_empty() {
            return Err(ApiError::field("reason", "person and reason are required"));
        }
        if self.paused {
            return Err(ApiError::new(Code::Paused, "the daemon is paused"));
        }
        let choice = self.choice_of(body.choice)?;
        let decider = Decider {
            who: &body.person,
            note: &body.reason,
            at_ms: now_ms(),
        };
        let config = self.engine_config();
        let done = resolve(&config, &body.conflict, &choice, decider).map_err(conflict_error)?;
        if !done.already {
            self.reopen();
        }
        let data = json!({ "conflict": body.conflict, "choice": choice_json(&choice),
            "already": done.already });
        let _seq = self.emit("conflict.resolved", data, Some(meta))?;
        Ok(
            json!({ "conflict": done.decision.conflict, "decision": decision_json(&done.decision),
            "preview": preview_json(&done.preview), "already": done.already }),
        )
    }
}
