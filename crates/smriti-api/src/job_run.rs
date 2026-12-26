//! Jobs in the worker: queueing fetch and adopt jobs, cancelling, and running them item by
//! item, serving requests between items.

use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_engine::Offer;
use smriti_layout::adopted::{self, AdoptConfig, DigestCheck, ForeignCheck, Found};

use crate::changes::{allowed_path, file_error, object_field};
use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::fetch::{ATTEMPTS_MAX, Fetched, fetch_one, path_is_valid, under_roots};
use crate::ids::{object_text, parse_object};
use crate::jobs::{AdoptSpec, Counts, ITEMS_KEPT, Item, Job, JobKind, JobState, Progress};
use crate::reads::parse;
use crate::worker::{JobEnd, Meta, Worker};

/// The most items of one fetch.
const FETCH_ITEMS_MAX: usize = 10_000;
/// Items between two saves of the job table.
const SAVE_EVERY: u64 = 100;

#[derive(Deserialize)]
struct FetchItem {
    object: String,
    destination: String,
}

#[derive(Deserialize)]
struct FetchBody {
    items: Vec<FetchItem>,
}

#[derive(Deserialize)]
struct AdoptBody {
    root: String,
    manifest_suffix: String,
    #[serde(default)]
    foreign_digest_method: String,
    #[serde(default)]
    labels: Value,
}

#[derive(Deserialize)]
struct CancelBody {
    job: u64,
}

/// Where an item's result goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    /// The item at this place in the list (fetch).
    At(usize),
    /// A new item at the end (adopt).
    Push,
}

/// Puts an item's result in its place, keeping at most `ITEMS_KEPT` items.
fn place_item(job: &mut Job, slot: Slot, item: Item) {
    match slot {
        Slot::At(at) => {
            if let Some(kept) = job.items.get_mut(at) {
                *kept = item;
            }
        }
        Slot::Push => {
            job.items.push(item);
            if job.items.len() > ITEMS_KEPT {
                let _oldest = job.items.remove(0);
            }
        }
    }
}

/// A new job, queued.
fn new_job(kind: JobKind, items: Vec<Item>, meta: &Meta) -> Job {
    let total = u64::try_from(items.len())
        .ok()
        .filter(|_| kind == JobKind::Fetch);
    Job {
        job: 0,
        kind,
        state: JobState::Queued,
        priority: (if kind == JobKind::Fetch {
            "person"
        } else {
            "new"
        })
        .to_owned(),
        created_ms: now_ms(),
        started_ms: None,
        finished_ms: None,
        resumed_after_restart: false,
        progress: Progress {
            total,
            ..Progress::default()
        },
        counts: Counts::default(),
        items,
        adopt: None,
        idempotency_key: meta.key.clone(),
        person: meta.person.clone(),
        cancelling: false,
    }
}

/// The counts field an item result adds to.
fn count_of<'a>(counts: &'a mut Counts, result: &str) -> &'a mut u64 {
    match result {
        "sent" | "accepted" | "already_accepted" => &mut counts.sent,
        "refused" | "held_back" => &mut counts.refused,
        _ => &mut counts.failed,
    }
}

/// The measured rate and the time left.
fn rate_and_eta(progress: &mut Progress, started_ms: Option<u64>) {
    let elapsed = started_ms.map_or(0, |started| now_ms().saturating_sub(started));
    progress.rate_bps = progress
        .bytes_done
        .checked_mul(1_000)
        .and_then(|scaled| scaled.checked_div(elapsed))
        .filter(|rate| *rate > 0);
    progress.eta_ms = match (progress.bytes_total, progress.rate_bps) {
        (Some(total), Some(rate)) => total
            .saturating_sub(progress.bytes_done)
            .checked_mul(1_000)
            .and_then(|scaled| scaled.checked_div(rate)),
        _ => None,
    };
}

/// The final state of a job that ran to its end.
fn final_state(job: &Job) -> JobState {
    let counts = job.counts;
    let missed = counts.refused.saturating_add(counts.failed);
    if job.cancelling {
        JobState::Cancelled
    } else if missed == 0 {
        JobState::Done
    } else if counts.sent == 0 {
        JobState::Failed
    } else {
        JobState::PartlyFailed
    }
}

/// The items of a fetch still pending: their places, objects and destinations.
fn pending_items(job: &Job) -> Vec<(usize, String, String)> {
    job.items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.result == "pending")
        .map(|(index, item)| {
            let object = item.object.clone().unwrap_or_default();
            (index, object, item.destination.clone().unwrap_or_default())
        })
        .collect()
}

/// A fetch item's result, and the bytes it sent.
fn fetched_item(
    (object, destination): (String, String),
    fetched: Fetched,
    attempts: u32,
) -> (Item, u64) {
    let (result, reason, bytes) = match fetched {
        Fetched::Sent(bytes) => ("sent", None, bytes),
        Fetched::Refused(reason) => ("refused", Some(reason), 0),
        Fetched::Failed(reason) => ("failed", Some(reason), 0),
    };
    let item = Item {
        object: Some(object),
        destination: Some(destination),
        result: result.to_owned(),
        reason: reason.map(str::to_owned),
        attempts,
        path: None,
    };
    (item, bytes)
}

fn job_meta(job: &Job) -> Meta {
    Meta {
        key: job.idempotency_key.clone(),
        person: job.person.clone(),
    }
}

impl Worker {
    pub(crate) fn queue_fetch(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: FetchBody = parse(body)?;
        if body.items.is_empty() || body.items.len() > FETCH_ITEMS_MAX {
            return Err(ApiError::field("items", "1 to 10,000 items"));
        }
        let mut items = Vec::with_capacity(body.items.len());
        for (index, item) in body.items.into_iter().enumerate() {
            let field = format!("items[{index}]");
            let _object = object_field(&item.object, &field)?;
            if !path_is_valid(Path::new(&item.destination)) {
                let message = format!("{field}.destination is not absolute or has ..");
                return Err(
                    ApiError::new(Code::PathInvalid, message).with(json!({ "field": field }))
                );
            }
            items.push(Item {
                object: Some(item.object),
                destination: Some(item.destination),
                result: "pending".to_owned(),
                ..Item::default()
            });
        }
        self.queue_job(new_job(JobKind::Fetch, items, meta), meta)
    }

    pub(crate) fn queue_adopt(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: AdoptBody = parse(body)?;
        let _root = allowed_path(&body.root, "root", &self.shared.config.offer_roots)?;
        if body.manifest_suffix.is_empty() {
            return Err(ApiError::field("manifest_suffix", "required"));
        }
        let mut job = new_job(JobKind::Adopt, Vec::new(), meta);
        job.adopt = Some(AdoptSpec {
            root: body.root,
            manifest_suffix: body.manifest_suffix,
            foreign_digest_method: body.foreign_digest_method,
            labels: body.labels,
        });
        self.queue_job(job, meta)
    }

    fn queue_job(&mut self, job: Job, meta: &Meta) -> Result<Value, ApiError> {
        let job = self.shared.jobs().queue(job).map_err(file_error)?;
        let data = json!({ "job": job.job, "kind": job.kind, "items": job.items.len() });
        let _seq = self.emit("job.queued", data, Some(meta))?;
        Ok(job.to_json())
    }

    pub(crate) fn cancel(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: CancelBody = parse(body)?;
        let mut jobs = self.shared.jobs();
        let job = jobs
            .get_mut(body.job)
            .ok_or_else(|| ApiError::new(Code::UnknownJob, "no such job"))?;
        if job.state.is_final() {
            let details = json!({ "job": job.to_json() });
            return Err(ApiError::new(Code::JobFinished, "the job had ended").with(details));
        }
        job.cancelling = true;
        let queued = job.state == JobState::Queued;
        if queued {
            job.state = JobState::Cancelled;
            job.finished_ms = Some(now_ms());
        }
        let mut answer = job.to_json();
        jobs.save().map_err(file_error)?;
        drop(jobs);
        if let Some(fields) = answer.as_object_mut() {
            let _earlier = fields.insert("state".to_owned(), json!("cancelled"));
        }
        let _seq = self.emit("job.cancelled", json!({ "job": body.job }), Some(meta))?;
        if queued {
            self.finished_event(body.job);
        }
        Ok(answer)
    }

    /// Runs job `number` to its end, or until the API stops.
    pub(crate) fn run_job(&mut self, number: u64) {
        let Some((kind, meta, resumed)) = self.start_job(number) else {
            return;
        };
        let data = json!({ "job": number, "kind": kind, "resumed_after_restart": resumed });
        let _seq = self.emit("job.started", data, Some(&meta));
        let flow = match kind {
            JobKind::Fetch => self.run_fetch(number),
            JobKind::Adopt => self.run_adopt(number),
        };
        if flow == ControlFlow::Break(JobEnd::Stopping) {
            let _saved = self.shared.jobs().save();
            return;
        }
        let mut jobs = self.shared.jobs();
        if let Some(job) = jobs.get_mut(number) {
            job.state = final_state(job);
            job.finished_ms = Some(now_ms());
            if job.state == JobState::Done {
                job.progress.eta_ms = Some(0);
            }
        }
        let _saved = jobs.save();
        drop(jobs);
        self.finished_event(number);
    }

    /// Marks the job running; its kind, who queued it, and whether a restart took it up.
    fn start_job(&mut self, number: u64) -> Option<(JobKind, Meta, bool)> {
        let mut jobs = self.shared.jobs();
        let job = jobs.get_mut(number)?;
        job.state = JobState::Running;
        job.started_ms = Some(now_ms());
        let started = (job.kind, job_meta(job), job.resumed_after_restart);
        let _saved = jobs.save();
        Some(started)
    }

    fn finished_event(&mut self, number: u64) {
        let job = self.shared.jobs().get(number).cloned();
        if let Some(job) = job {
            let data = json!({ "job": number, "state": job.state, "counts": job.counts });
            let _seq = self.emit("job.finished", data, Some(&job_meta(&job)));
        }
    }

    fn run_fetch(&mut self, number: u64) -> ControlFlow<JobEnd> {
        let items = self
            .shared
            .jobs()
            .get(number)
            .map(pending_items)
            .unwrap_or_default();
        self.set_bytes_total(number, &items);
        for (index, object, destination) in items {
            if let ControlFlow::Break(end) = self.between_items(number) {
                return ControlFlow::Break(end);
            }
            let (fetched, attempts) = self.fetch_item(&object, Path::new(&destination));
            let (item, bytes) = fetched_item((object, destination), fetched, attempts);
            self.note_item(number, (Slot::At(index), item), bytes);
        }
        ControlFlow::Continue(())
    }

    /// The bytes of every known object of a fetch.
    fn set_bytes_total(&mut self, number: u64, items: &[(usize, String, String)]) {
        let Some(engine) = self.engine.as_ref() else {
            return;
        };
        let total = items
            .iter()
            .filter_map(|(_, object, _)| parse_object(object))
            .filter_map(|object| engine.record(object).ok().flatten())
            .fold(0_u64, |sum, record| sum.saturating_add(record.size.0));
        if let Some(job) = self.shared.jobs().get_mut(number) {
            job.progress.bytes_total = Some(total);
        }
    }

    /// One fetch item, tried again while it fails, at most `ATTEMPTS_MAX` times in all.
    fn fetch_item(&mut self, object: &str, destination: &Path) -> (Fetched, u32) {
        if !under_roots(destination, &self.shared.config.fetch_roots) {
            return (Fetched::Refused("path_not_allowed"), 0);
        }
        let Some(object) = parse_object(object) else {
            return (Fetched::Refused("unknown_object"), 0);
        };
        let mut outcome = (Fetched::Failed("no_reachable_copy"), 0);
        for attempt in 1..=ATTEMPTS_MAX {
            let Some(engine) = self.engine.as_ref() else {
                break;
            };
            let (fetched, damaged) = fetch_one(engine, &self.attached, object, destination);
            outcome = (fetched, attempt);
            // A copy that did not hash to its name is checked by the archive itself: recorded
            // damaged, set aside and repaired from a good copy.
            for place in damaged {
                let _checked = self.with_engine(|engine| engine.request_check(place));
            }
            if !matches!(outcome.0, Fetched::Failed(_)) {
                break;
            }
        }
        outcome
    }

    /// Records an item's result in its job, and writes `job.item`.
    fn note_item(&mut self, number: u64, (slot, item): (Slot, Item), bytes: u64) {
        let mut jobs = self.shared.jobs();
        let Some(job) = jobs.get_mut(number) else {
            return;
        };
        let count = count_of(&mut job.counts, &item.result);
        *count = count.saturating_add(1);
        job.progress.done = job.progress.done.saturating_add(1);
        job.progress.bytes_done = job.progress.bytes_done.saturating_add(bytes);
        rate_and_eta(&mut job.progress, job.started_ms);
        let index = match slot {
            Slot::At(index) => index,
            Slot::Push => {
                usize::try_from(job.progress.done.saturating_sub(1)).unwrap_or(usize::MAX)
            }
        };
        let data = json!({ "job": number, "index": index, "object": item.object,
            "destination": item.destination, "path": item.path, "result": item.result,
            "reason": item.reason });
        place_item(job, slot, item);
        let meta = job_meta(job);
        let save = job.progress.done.checked_rem(SAVE_EVERY) == Some(0);
        if save {
            let _saved = jobs.save();
        }
        drop(jobs);
        let _seq = self.emit("job.item", data, Some(&meta));
    }

    fn run_adopt(&mut self, number: u64) -> ControlFlow<JobEnd> {
        let spec = self
            .shared
            .jobs()
            .get(number)
            .and_then(|job| job.adopt.clone())
            .unwrap_or_default();
        let config = AdoptConfig::new(&spec.manifest_suffix, &spec.foreign_digest_method);
        let root = PathBuf::from(&spec.root);
        let mut end = None;
        let walk = adopted::adopt(&root, &config, None, &mut |found| {
            if let ControlFlow::Break(stop) = self.between_items(number) {
                end = Some(stop);
                return ControlFlow::Break(());
            }
            self.adopt_found(number, &root, found);
            ControlFlow::Continue(())
        });
        if let Some(stop) = end {
            return ControlFlow::Break(stop);
        }
        if walk.is_err() {
            let item = Item {
                path: Some(spec.root),
                result: "failed".to_owned(),
                reason: Some("io".to_owned()),
                attempts: 1,
                ..Item::default()
            };
            self.note_item(number, (Slot::Push, item), 0);
        }
        ControlFlow::Continue(())
    }

    /// Writes the `object.*` event of a file an adopt offered.
    fn adopt_event(&mut self, number: u64, object: &str, result: &str) {
        let data = json!({ "object": object, "valid_copies": null, "job": number });
        let meta = self
            .shared
            .jobs()
            .get(number)
            .map(job_meta)
            .unwrap_or_default();
        let _seq = self.emit(&format!("object.{result}"), data, Some(&meta));
    }

    /// Offers one file the walk found, if it is an object whose stated hashes agree.
    fn adopt_found(&mut self, number: u64, root: &Path, found: Found) {
        let Found::Object(entry) = found else {
            return;
        };
        let offer = Offer::from_adopted(root, &entry);
        let path = offer.path.display().to_string();
        let object = object_text(offer.object());
        let differs = entry.stated_whole == DigestCheck::Differs
            || entry.foreign_check == ForeignCheck::Differs;
        let (result, reason) = if differs {
            ("held_back", Some("digest_mismatch"))
        } else {
            match self.offer_one(offer) {
                Ok(outcome) => (outcome.name(), None),
                Err(_) => ("failed", Some("io")),
            }
        };
        if !differs && result != "failed" {
            self.adopt_event(number, &object, result);
        }
        let failed = result == "not_accepted";
        let item = Item {
            object: Some(object),
            path: Some(path),
            result: result.to_owned(),
            reason: reason
                .map(str::to_owned)
                .or_else(|| failed.then(|| "not_accepted".to_owned())),
            attempts: 1,
            destination: None,
        };
        let bytes = if failed { 0 } else { entry.size };
        self.note_item(number, (Slot::Push, item), bytes);
    }
}
