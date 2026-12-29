//! The worker's answers that change nothing: status, places, query and lists; and the
//! dispatch of every command.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use smriti_core::{DomainLevel, ObjectRecord, TimeMs};
use smriti_engine::Engine;

use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::ids::{object_text, parse_object, place_text};
use crate::records::{self, Rule, record_json};
use crate::worker::{Command, Meta, Worker};

/// A day in milliseconds.
const DAY_MS: u64 = 86_400_000;
/// The most ids one query asks.
const QUERY_IDS_MAX: usize = 1_000;

/// Every feature and whether this version builds it.
const FEATURES: &[(&str, bool)] = &[
    ("status", true),
    ("query_ids", true),
    ("objects_list", true),
    ("offer", true),
    ("adopt", true),
    ("places_attach", true),
    ("holds", true),
    ("approvals", true),
    ("fetch", true),
    ("jobs", true),
    ("cancel", true),
    ("pause", true),
    ("events", true),
    ("places_list", true),
    ("protection", true),
    ("holds_list", true),
    ("job_progress", true),
    ("labels", false),
    ("media", true),
    ("at_risk", false),
    ("query_labels", false),
    ("objects_by_label", true),
    ("conflicts", true),
    ("config", true),
    ("places_live", false),
    ("volumes", true),
    ("places_s3", false),
    ("places_http", false),
    ("encryption", false),
    ("policy", true),
    ("retention", true),
    ("due_list", true),
    ("approvals_n", true),
    ("removal_certificates", true),
    ("decision_audit", false),
    ("corrections", true),
    ("head_anchor", false),
    ("views", false),
    ("share_lock", false),
    ("holds_named", false),
    ("holds_selector", false),
    ("allow_unreachable_override", false),
    ("job_priorities", false),
    ("job_windows", false),
    ("bandwidth_cap", false),
    ("health_gate", false),
    ("telemetry", false),
    ("drill", false),
    ("events_sse", false),
    ("grpc", false),
];

/// A body read into its typed form.
pub fn parse<T: DeserializeOwned>(body: Value) -> Result<T, ApiError> {
    serde_json::from_value(body).map_err(|error| ApiError::new(Code::BadRequest, error.to_string()))
}

/// The counting rule of `engine`, with the level and target of the settings.
pub fn rule_of<'a>(engine: &'a Engine, level: DomainLevel, target: u64) -> Rule<'a> {
    Rule {
        table: engine.index().places(),
        level,
        target,
        now: TimeMs(now_ms()),
    }
}

#[derive(Deserialize)]
struct QueryBody {
    objects: Vec<String>,
    labels: Option<Value>,
    #[serde(rename = "where")]
    condition: Option<Value>,
}

impl Worker {
    /// Carries out one command.
    pub(crate) fn carry(&mut self, command: Command, meta: &Meta) -> Result<Value, ApiError> {
        if self.read_only && command.changes() {
            return Err(crate::read_only::refusal());
        }
        match command {
            Command::Status => self.status(),
            Command::Places => Ok(self.places()),
            Command::Objects(page) => self.objects(&page),
            Command::Query(body) => self.query(body),
            Command::Offer(body) => self.offer(body, meta),
            Command::Adopt(body) => self.queue_adopt(body, meta),
            Command::Attach(body) => self.attach(body, meta, true),
            Command::Detach(body) => self.attach(body, meta, false),
            Command::HoldSet(body) => self.hold_set(body, meta),
            Command::HoldRelease(body) => self.hold_release(body, meta),
            Command::Approve(body) => self.approve(body, meta),
            Command::Fetch(body) => self.queue_fetch(body, meta),
            Command::Cancel(body) => self.cancel(body, meta),
            Command::Pause(body) => self.pause(body, meta, true),
            Command::Resume(body) => self.pause(body, meta, false),
            Command::ReadOnly(body) => self.set_read_only(body, meta),
            Command::Readback(body) => self.readback(body, meta),
            Command::ReadbackSeen(place) => self.readback_seen(&place),
            Command::Describe(body) => self.describe_place(body, meta),
            Command::GroupDevices(body) => self.group_devices(body, meta),
            Command::VolumeAttach(body) => self.attach_volume(body, meta),
            Command::VolumeDetach(body) => self.detach_volume(body, meta),
            Command::Correct(body) => self.correct(body, meta, false),
            Command::RevokeCorrection(body) => self.correct(body, meta, true),
            Command::Volume(command) => self.carry_volume(command, meta),
            Command::Governed(command) => self.carry_governed(command, meta),
            Command::Conflicts => self.list_conflicts(),
            Command::ConfigGet => Ok(self.config_get()),
            Command::ConfigPatch(body) => self.config_patch(body, meta),
            Command::ConflictPreview(body) => self.preview_conflict(body),
            Command::ConflictResolve(body) => self.resolve_conflict(body, meta),
        }
    }

    /// The counting rule of the open engine.
    pub(crate) fn rule(&self) -> Option<Rule<'_>> {
        let settings = self.shared.live().engine.settings.clone();
        let engine = self.engine.as_ref()?;
        Some(rule_of(
            engine,
            settings.count_level,
            settings.copies_target,
        ))
    }

    /// The counts of the report.
    pub(crate) fn counts(&self) -> Value {
        let Some(engine) = self.engine.as_ref() else {
            return Value::Null;
        };
        let report = engine.report();
        json!({
            "objects": engine.index().len(),
            "offered": report.offered,
            "accepted": report.accepted,
            "already_accepted": report.already_accepted,
            "not_accepted": report.not_accepted,
            "receipts": report.receipts,
            "committed": report.committed,
            "replayed": report.replayed,
            "failures": report.failures,
            "steps": report.steps,
            "wishes": report.wishes,
        })
    }

    fn state_name(&self) -> &'static str {
        match (self.stop.is_some(), self.engine.is_some(), self.paused) {
            (true, _, _) => "stopped",
            (false, false, _) => "unavailable",
            _ if self.read_only => "read_only",
            (false, true, true) => "paused",
            (false, true, false) => "running",
        }
    }

    fn status(&self) -> Result<Value, ApiError> {
        let (stream, oldest, last) = self.shared.events.window();
        let protection = match (self.engine.as_ref(), self.rule()) {
            (Some(engine), Some(rule)) => records::protection(engine.index(), &rule)?,
            _ => Value::Null,
        };
        let places: Vec<Value> = self
            .place_specs()
            .into_iter()
            .map(|(place, attached)| json!({ "place": place_text(place), "attached": attached }))
            .collect();
        let (queued, running) = self.shared.jobs().waiting();
        let features: serde_json::Map<String, Value> = FEATURES
            .iter()
            .map(|(name, built)| ((*name).to_owned(), json!(built)))
            .collect();
        Ok(json!({
            "api_version": "1",
            "daemon_version": env!("CARGO_PKG_VERSION"),
            "stream": stream, "last_seq": last, "oldest_seq": oldest,
            "state": self.state_name(),
            "epoch": self.engine.as_ref().map(|engine| engine.epoch().0),
            "places": places, "counts": self.counts(), "protection": protection,
            "jobs": { "queued": queued, "running": running },
            "features": features,
        }))
    }

    /// The configured places, sorted by id, with whether each is attached.
    fn place_specs(&self) -> Vec<(smriti_core::PlaceId, bool)> {
        let mut places: Vec<_> = self
            .shared
            .config
            .engine
            .places
            .iter()
            .map(|spec| (spec.id, self.attached.contains(&spec.id)))
            .collect();
        places.sort();
        places
    }

    fn places(&self) -> Value {
        let mut specs: Vec<_> = self.shared.config.engine.places.iter().collect();
        specs.sort_by_key(|spec| spec.id);
        let places: Vec<Value> = specs
            .into_iter()
            .map(|spec| {
                let (site, device, volume) = spec.nodes;
                let removable = spec.volume.is_some();
                let checked_out = (removable)
                    .then(|| {
                        self.engine
                            .as_ref()
                            .map(|engine| engine.volume_custody(spec.id).checked_out.is_some())
                    })
                    .flatten();
                json!({
                    "removable": removable, "checked_out": checked_out,
                    "place": place_text(spec.id), "attached": self.attached.contains(&spec.id),
                    "site": site.0, "device": device.0, "device_group": null, "volume": volume.0,
                    "media_kind": null, "offline": spec.offline_only,
                    "check_age_days": spec.check_age_ms.checked_div(DAY_MS),
                    "last_full_check_ms": null, "can_hold": spec.can_hold, "read_only": false,
                    "used_bytes": null, "free_bytes": null, "total_bytes": null,
                })
            })
            .collect();
        json!({ "places": places })
    }

    fn query(&mut self, body: Value) -> Result<Value, ApiError> {
        let body: QueryBody = parse(body)?;
        if body.labels.is_some() || body.condition.is_some() {
            return Err(ApiError::not_built("query_labels"));
        }
        if body.objects.len() > QUERY_IDS_MAX {
            return Err(ApiError::field("objects", "at most 1,000 ids"));
        }
        let ids = body
            .objects
            .iter()
            .map(|text| {
                parse_object(text).ok_or_else(|| ApiError::field("objects", "not an object id"))
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        let _open = self.engine()?;
        let rule = self
            .rule()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "not open"))?;
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "not open"))?;
        let holds = self.shared.holds();
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            let text = object_text(id);
            let value = match engine
                .record(id)
                .map_err(|_| ApiError::new(Code::Internal, "index"))?
            {
                Some(record) => with_waiting(
                    &record,
                    engine,
                    record_json(&record, &rule, holds.count_on(&text)),
                ),
                None => json!({ "object": text, "found": false }),
            };
            records.push(value);
        }
        Ok(json!({ "records": records }))
    }

    fn objects(&mut self, page: &crate::worker::ObjectsPage) -> Result<Value, ApiError> {
        let _open = self.engine()?;
        let rule = self
            .rule()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "not open"))?;
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "not open"))?;
        let window = (page.filter, page.after.as_deref(), page.limit);
        records::list_page(engine.index(), &rule, window, page.label.as_ref())
    }
}

/// The record of `object` as answered, or `unknown_object`.
pub fn known_record(
    engine: &Engine,
    object: smriti_core::ObjectId,
) -> Result<smriti_core::ObjectRecord, ApiError> {
    engine
        .record(object)
        .map_err(|error| ApiError::new(Code::Internal, error.to_string()))?
        .ok_or_else(|| ApiError::new(Code::UnknownObject, "the archive has no such object"))
}

/// A record with why its approved removal waits, as the archive last said (null when none).
fn with_waiting(record: &ObjectRecord, engine: &Engine, mut value: Value) -> Value {
    let waiting = (!record.approvals.is_empty())
        .then(|| engine.report().removal_waiting.get(&record.object).copied())
        .flatten();
    if let Some(fields) = value.as_object_mut() {
        let _none = fields.insert("removal_waiting".to_owned(), json!(waiting));
    }
    value
}
