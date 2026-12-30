//! The worker's commands that change the archive: offer, attach and detach, holds, approvals,
//! pause and resume.

use std::collections::BTreeMap;
use std::fs::File;
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::{Decision, ObjectId, PlaceId};
use smriti_engine::{Engine, Offer};
use smriti_layout::native::manifest::ObjectManifest;
use smriti_store::sha256_of;

use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::fetch::{path_is_valid, under_roots};
use crate::holds::Hold;
use crate::ids::{object_text, parse_object, parse_place, place_text};
use crate::reads::{known_record, parse};
use crate::records::record_json;
use crate::worker::{Meta, Worker, taken};

/// Bytes read at a time while hashing an offered file.
const BUFFER_BYTES: u32 = 65_536;
/// The most labels on one object.
const LABELS_MAX: usize = 32;
/// The most bytes of a label's value.
const LABEL_VALUE_BYTES_MAX: usize = 256;
/// The most bytes of a reason.
const REASON_BYTES_MAX: usize = 1_024;

#[derive(Deserialize)]
struct OfferBody {
    path: String,
    sha256: Option<String>,
    #[serde(default)]
    labels: BTreeMap<String, String>,
    origin: Option<String>,
    #[serde(default)]
    names: Vec<String>,
    derived_from: Option<String>,
}

#[derive(Deserialize)]
struct PlaceBody {
    place: String,
}

#[derive(Deserialize)]
struct HoldBody {
    object: String,
    person: String,
    reason: String,
    kind: String,
    until_ms: Option<u64>,
}

#[derive(Deserialize)]
struct ReleaseBody {
    hold: u64,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct ApproveBody {
    object: String,
    place: String,
    approvers: Vec<String>,
    reason: String,
    approvers_required: Option<u64>,
}

#[derive(Deserialize)]
struct ReasonBody {
    #[serde(default)]
    reason: String,
}

/// How an offer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Its first copy is durable and journaled.
    Accepted,
    /// It was accepted before.
    AlreadyAccepted,
    /// No place could take it.
    NotAccepted,
}

impl Outcome {
    /// The wire form.
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Accepted => "accepted",
            Outcome::AlreadyAccepted => "already_accepted",
            Outcome::NotAccepted => "not_accepted",
        }
    }
}

/// Checks labels: keys `[a-z0-9_.-]{1,64}`, values at most 1,024 bytes, at most 64.
fn check_labels(labels: &BTreeMap<String, String>) -> Result<(), ApiError> {
    let fits = labels.len() <= LABELS_MAX
        && labels
            .iter()
            .all(|(key, value)| key_fits(key) && value_fits(value));
    if fits {
        Ok(())
    } else {
        let rule = "keys of a-z0-9._- (1 to 64, a letter or digit first), values 1 to 256 bytes";
        Err(ApiError::field(
            "labels",
            format!("{rule}, at most 32 labels"),
        ))
    }
}

/// A label key: 1 to 64 bytes of `a-z0-9._-`, a letter or a digit first.
fn key_fits(key: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "_.-".contains(c);
    let first = key
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    first && key.len() <= 64 && key.chars().all(allowed)
}

/// A label value: 1 to 256 bytes without control characters.
fn value_fits(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= LABEL_VALUE_BYTES_MAX
        && !value.chars().any(char::is_control)
}

/// An object id field.
pub fn object_field(text: &str, field: &str) -> Result<ObjectId, ApiError> {
    parse_object(text).ok_or_else(|| ApiError::field(field, "not 64 lowercase hex characters"))
}

/// A reason field: 1 to 1,024 bytes.
pub(crate) fn reason_field(reason: &str) -> Result<(), ApiError> {
    if reason.is_empty() || reason.len() > REASON_BYTES_MAX {
        return Err(ApiError::field("reason", "1 to 1,024 bytes"));
    }
    Ok(())
}

/// A path field that must be valid and lie under `roots`.
pub fn allowed_path(text: &str, field: &str, roots: &[PathBuf]) -> Result<PathBuf, ApiError> {
    let path = PathBuf::from(text);
    if !path_is_valid(&path) {
        let error = ApiError::new(
            Code::PathInvalid,
            format!("{field} is not absolute or has .."),
        );
        return Err(error.with(json!({ "field": field })));
    }
    if !under_roots(&path, roots) {
        let error = ApiError::new(
            Code::PathNotAllowed,
            format!("{field} is outside the roots"),
        );
        return Err(error.with(json!({ "field": field })));
    }
    Ok(path)
}

/// The labels of an offer, in key order.
fn label_list(labels: &BTreeMap<String, String>) -> Vec<smriti_core::Label> {
    labels
        .iter()
        .map(|(key, value)| smriti_core::Label {
            key: key.clone(),
            value: value.clone(),
        })
        .collect()
}

/// An offered object's manifest.
fn manifest_of(
    object: ObjectId,
    size: u64,
    (origin, derived, names): (Option<String>, Option<ObjectId>, Vec<String>),
) -> ObjectManifest {
    ObjectManifest {
        id: smriti_layout::ObjectId(object.0),
        size,
        origin: origin.unwrap_or_default(),
        derived_from: derived.map(|id| smriti_layout::ObjectId(id.0)),
        foreign: Vec::new(),
        names,
    }
}

/// The size and SHA-256 of a file.
fn hash_file(path: &std::path::Path) -> Result<(u64, ObjectId), ApiError> {
    let unreadable = |error: std::io::Error| {
        ApiError::new(
            Code::FileUnreadable,
            format!("the file cannot be read: {error}"),
        )
    };
    let mut file = File::open(path).map_err(unreadable)?;
    let (size, digest) = sha256_of(&mut file, BUFFER_BYTES).map_err(unreadable)?;
    Ok((size, ObjectId(digest)))
}

impl Worker {
    pub(crate) fn offer(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: OfferBody = parse(body)?;
        check_labels(&body.labels)?;
        let path = allowed_path(&body.path, "path", &self.offer_roots())?;
        let given = body
            .sha256
            .as_deref()
            .map(|text| object_field(text, "sha256"))
            .transpose()?;
        let derived = body
            .derived_from
            .as_deref()
            .map(|text| object_field(text, "derived_from"));
        let derived = derived.transpose()?;
        let _open = self.engine_for_change()?;
        let (size, object) = hash_file(&path)?;
        if given.is_some_and(|given| given != object) {
            return Err(ApiError::new(
                Code::DigestMismatch,
                "the file's SHA-256 is not the one given",
            ));
        }
        let data =
            json!({ "object": object_text(object), "path": body.path, "labels": body.labels });
        let _seq = self.emit("object.offered", data, Some(meta))?;
        let labels = label_list(&body.labels);
        let labels_kept = !labels.is_empty();
        let manifest = manifest_of(object, size, (body.origin, derived, body.names));
        let rule_labels = body.labels.clone();
        let outcome = self.offer_one_labelled(Offer { path, manifest }, labels)?;
        self.retain_by_rule((object, outcome), &rule_labels, meta)?;
        let (record, valid) = self.answered_record(object)?;
        let data = json!({ "object": object_text(object), "valid_copies": valid, "job": null });
        let _seq = self.emit(&format!("object.{}", outcome.name()), data, Some(meta))?;
        Ok(
            json!({ "object": object_text(object), "outcome": outcome.name(),
            "copies": record.get("copies").cloned().unwrap_or(Value::Null),
            "labels_kept": labels_kept }),
        )
    }

    /// A newly kept object whose labels match a retention rule is kept that rule's days from
    /// now: set journaled, as `POST /v1/retention/set` would.
    fn retain_by_rule(
        &mut self,
        (object, outcome): (ObjectId, Outcome),
        labels: &BTreeMap<String, String>,
        meta: &Meta,
    ) -> Result<(), ApiError> {
        if outcome != Outcome::Accepted {
            return Ok(());
        }
        let rule = self.shared.config.retention_rules.iter().find(|rule| {
            labels
                .get(&rule.key)
                .is_some_and(|value| *value == rule.value)
        });
        let Some(rule) = rule else {
            return Ok(());
        };
        let until = now_ms().saturating_add(rule.days.saturating_mul(86_400_000));
        let body = serde_json::json!({
            "object": object_text(object), "until_ms": until, "person": "retention-rule",
        });
        self.set_retention(body, meta).map(|_answer| ())
    }

    /// Where offered files may lie: the configured roots and the home's intake folder.
    fn offer_roots(&self) -> Vec<std::path::PathBuf> {
        let mut roots = self.shared.config.offer_roots.clone();
        roots.push(crate::upload::intake_folder(
            &self.shared.config.engine.home,
        ));
        roots
    }

    /// The record as answered and its valid copies; an object not in the index has none.
    fn answered_record(&mut self, object: ObjectId) -> Result<(Value, u64), ApiError> {
        let engine = self.engine()?;
        let Ok(record) = known_record(engine, object) else {
            return Ok((json!({ "copies": [] }), 0));
        };
        let rule = self
            .rule()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "not open"))?;
        let holds = self.shared.holds().count_on(&object_text(object));
        Ok((record_json(&record, &rule, holds), rule.valid(&record)))
    }

    /// Offers one object and runs until the archive has decided about it.
    pub(crate) fn offer_one(&mut self, offer: Offer) -> Result<Outcome, ApiError> {
        self.offer_one_labelled(offer, Vec::new())
    }

    /// Offers one object with its labels (kept with it, journaled) and runs until the archive has
    /// decided about it.
    pub(crate) fn offer_one_labelled(
        &mut self,
        offer: Offer,
        labels: Vec<smriti_core::Label>,
    ) -> Result<Outcome, ApiError> {
        let before = self.engine()?.report().clone();
        let answer = self.with_engine(|engine| engine.offer_labelled(offer, labels))?;
        taken(answer)?;
        self.with_engine(Engine::run_until_idle)?;
        let after = self.engine()?.report();
        let outcome = if after.accepted > before.accepted {
            Outcome::Accepted
        } else if after.already_accepted > before.already_accepted {
            Outcome::AlreadyAccepted
        } else {
            Outcome::NotAccepted
        };
        Ok(outcome)
    }

    /// A configured place.
    pub(crate) fn known_place(&self, text: &str) -> Result<PlaceId, ApiError> {
        let place = parse_place(text).ok_or_else(|| ApiError::field("place", "not a UUID"))?;
        if !self
            .shared
            .config
            .engine
            .places
            .iter()
            .any(|spec| spec.id == place)
        {
            return Err(ApiError::new(
                Code::UnknownPlace,
                "the daemon was not opened with this place",
            ));
        }
        Ok(place)
    }

    pub(crate) fn attach(
        &mut self,
        body: Value,
        meta: &Meta,
        attach: bool,
    ) -> Result<Value, ApiError> {
        let body: PlaceBody = parse(body)?;
        let place = self.known_place(&body.place)?;
        let _open = self.engine_for_change()?;
        if attach {
            self.with_engine(|engine| engine.attach(place))?;
            if !self.attached.contains(&place) {
                self.attached.push(place);
            }
        } else {
            self.with_engine(|engine| engine.set_away(place))?;
            self.attached.retain(|known| *known != place);
        }
        let kind = if attach {
            "place.attached"
        } else {
            "place.detached"
        };
        let _seq = self.emit(kind, json!({ "place": place_text(place) }), Some(meta))?;
        Ok(json!({ "place": place_text(place), "attached": attach }))
    }

    /// Gives the archive a person's decision.
    fn decide(&mut self, decision: Decision) -> Result<(), ApiError> {
        let answer = self.with_engine(|engine| engine.decide(decision))?;
        taken(answer)
    }

    pub(crate) fn hold_set(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: HoldBody = parse(body)?;
        reason_field(&body.reason)?;
        if body.person.is_empty() || body.kind.is_empty() || body.kind.len() > 64 {
            return Err(ApiError::field(
                "kind",
                "person and kind (1 to 64 bytes) are required",
            ));
        }
        let object = object_field(&body.object, "object")?;
        let _record = known_record(self.engine_for_change()?, object)?;
        let text = object_text(object);
        if self.shared.holds().count_on(&text) == 0 {
            self.decide(Decision::Hold { object })?;
        }
        let hold = Hold {
            hold: 0,
            object: text,
            kind: body.kind,
            reason: body.reason,
            person: body.person,
            set_ms: now_ms(),
            until_ms: body.until_ms,
        };
        let hold = self.shared.holds().insert(hold).map_err(file_error)?;
        let data = json!({ "hold": hold.hold, "object": hold.object, "kind": hold.kind,
            "reason": hold.reason, "until_ms": hold.until_ms });
        let _seq = self.emit("hold.set", data, Some(meta))?;
        serde_json::to_value(&hold)
            .map_err(|error| ApiError::new(Code::Internal, error.to_string()))
    }

    pub(crate) fn hold_release(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: ReleaseBody = parse(body)?;
        reason_field(&body.reason)?;
        if body.person.is_empty() {
            return Err(ApiError::field("person", "required"));
        }
        let _open = self.engine_for_change()?;
        let hold = self.shared.holds().get(body.hold).cloned();
        let hold =
            hold.ok_or_else(|| ApiError::new(Code::UnknownHold, "no open hold has this number"))?;
        let object = object_field(&hold.object, "object")?;
        let _removed = self.shared.holds().remove(hold.hold).map_err(file_error)?;
        if self.shared.holds().count_on(&hold.object) == 0 {
            self.decide(Decision::Release { object })?;
        }
        let data = json!({ "hold": hold.hold, "object": hold.object, "reason": body.reason });
        let _seq = self.emit("hold.released", data, Some(meta))?;
        let mut value = serde_json::to_value(&hold).unwrap_or_else(|_| json!({}));
        if let Some(fields) = value.as_object_mut() {
            let _earlier = fields.insert("released_ms".to_owned(), json!(now_ms()));
        }
        Ok(value)
    }

    pub(crate) fn approve(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: ApproveBody = parse(body)?;
        reason_field(&body.reason)?;
        if body.approvers.is_empty() || body.approvers.iter().any(String::is_empty) {
            return Err(ApiError::field("approvers", "at least one approver"));
        }
        // Distinct people, at least as many as the request and the policy ask.
        let mut distinct: Vec<&String> = body.approvers.iter().collect();
        distinct.sort();
        distinct.dedup();
        let policy_min = u64::from(
            self.engine_for_change()?
                .governance()
                .policy()
                .approvers_min,
        );
        let wanted = policy_min.max(body.approvers_required.unwrap_or(1));
        if u64::try_from(distinct.len()).unwrap_or(u64::MAX) < wanted {
            return Err(ApiError::refused("too_few_approvers"));
        }
        let object = object_field(&body.object, "object")?;
        let place = self.known_place(&body.place)?;
        let _record = known_record(self.engine_for_change()?, object)?;
        self.decide(Decision::ApproveRemoval { object, place })?;
        let data = json!({ "object": body.object, "place": place_text(place),
            "approvers": body.approvers, "reason": body.reason });
        let _seq = self.emit("removal.approved", data, Some(meta))?;
        Ok(json!({ "object": body.object, "place": place_text(place), "approved": true }))
    }

    pub(crate) fn pause(
        &mut self,
        body: Value,
        meta: &Meta,
        pause: bool,
    ) -> Result<Value, ApiError> {
        let body: ReasonBody = parse(body)?;
        if self.paused != pause {
            self.paused = pause;
            let kind = if pause {
                "daemon.paused"
            } else {
                "daemon.resumed"
            };
            let _seq = self.emit(kind, json!({ "reason": body.reason }), Some(meta))?;
        }
        let state = if pause { "paused" } else { "running" };
        Ok(json!({ "state": state }))
    }
}

/// The answer for a failed write of the API's own files.
pub fn file_error(error: std::io::Error) -> ApiError {
    ApiError::new(
        Code::Internal,
        format!("the daemon's own file failed: {error}"),
    )
}
