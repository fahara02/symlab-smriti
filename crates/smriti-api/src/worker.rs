//! The worker: one thread that owns the engine and does everything to it, one thing at a
//! time. Requests come in a channel; between them, and between the items of a job, the worker
//! runs the archive's own work, unless paused.

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};
use smriti_core::{Answer, ObjectId, PlaceId, Refused, Stop};
use smriti_engine::{Engine, EngineError, SystemHostClock};

use crate::config::{ApiConfig, StartError};
use crate::error::{ApiError, Code};
use crate::events::EventLog;
use crate::holds::HoldBook;
use crate::ids::place_text;
use crate::jobs::JobTable;
use crate::keys::KeyStore;
use crate::live_config::LiveConfig;
use crate::records::Filter;
use crate::token::Token;

/// How long the worker waits for a request before it runs the archive's own work.
const IDLE: Duration = Duration::from_millis(200);
/// A call not yet started.
pub const PENDING: u8 = 0;
/// A call the worker started.
pub const STARTED: u8 = 1;
/// A call its requester gave up on before it started.
pub const ABANDONED: u8 = 2;

/// What every thread of the API shares.
pub struct Shared {
    /// The configuration.
    pub config: ApiConfig,
    /// The token.
    pub token: Token,
    /// The event stream.
    pub events: EventLog,
    /// The kept answers.
    pub keys: KeyStore,
    /// The jobs.
    pub jobs: Mutex<JobTable>,
    /// The open holds.
    pub holds: Mutex<HoldBook>,
    /// The configuration in force, changed live.
    pub live: Mutex<LiveConfig>,
    /// Set when the API stops.
    pub stopping: AtomicBool,
}

impl Shared {
    /// The jobs, locked.
    pub fn jobs(&self) -> MutexGuard<'_, JobTable> {
        self.jobs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The live configuration, locked.
    pub fn live(&self) -> MutexGuard<'_, LiveConfig> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The holds, locked.
    pub fn holds(&self) -> MutexGuard<'_, HoldBook> {
        self.holds.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The volume commands beyond attach and detach.
#[derive(Clone, Debug, PartialEq)]
pub enum VolumeCommand {
    /// `POST /v1/volumes/label`.
    Label(Value),
    /// `POST /v1/volumes/checkout`.
    CheckOut(Value),
    /// `POST /v1/volumes/checkin`.
    CheckIn(Value),
    /// `POST /v1/volumes/location`.
    Location(Value),
    /// `POST /v1/volumes/custodian`.
    Custodian(Value),
    /// `GET /v1/volumes/custody?place=`.
    Custody(String),
}

/// The governance commands.
#[derive(Clone, Debug, PartialEq)]
pub enum Governed {
    /// `POST /v1/policy`.
    PolicySet(Value),
    /// `GET /v1/policy`.
    PolicyGet,
    /// `POST /v1/policy/unreachable_override`.
    AllowUnreachable(Value),
    /// `POST /v1/removals/request`.
    Request(Value),
    /// `POST /v1/removals/cancel`.
    Cancel(Value),
    /// `POST /v1/removals/purge_due` (its body is ignored).
    PurgeDue(Value),
    /// `POST /v1/retention/set`.
    Retention(Value),
    /// `GET /v1/due?today_ms=`.
    Due(Option<u64>),
    /// `POST /v1/certificates/issue`.
    Issue(Value),
    /// `POST /v1/policy/setting`.
    Setting(Value),
    /// `GET /v1/certificates?object=`.
    Certificates(String),
}

/// A page of `GET /v1/objects`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectsPage {
    /// Which objects.
    pub filter: Filter,
    /// Only objects with this label (key, value).
    pub label: Option<(String, String)>,
    /// The cursor.
    pub after: Option<String>,
    /// The most ids.
    pub limit: usize,
}

/// What a request asks of the worker.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `GET /v1/status`.
    Status,
    /// `GET /v1/places`.
    Places,
    /// `GET /v1/objects`.
    Objects(ObjectsPage),
    /// `POST /v1/query`.
    Query(Value),
    /// `POST /v1/offer`.
    Offer(Value),
    /// `POST /v1/adopt`.
    Adopt(Value),
    /// `POST /v1/places/attach`.
    Attach(Value),
    /// `POST /v1/places/detach`.
    Detach(Value),
    /// `POST /v1/holds/set`.
    HoldSet(Value),
    /// `POST /v1/holds/release`.
    HoldRelease(Value),
    /// `POST /v1/removals/approve`.
    Approve(Value),
    /// `POST /v1/fetch`.
    Fetch(Value),
    /// `POST /v1/jobs/cancel`.
    Cancel(Value),
    /// `POST /v1/pause`.
    Pause(Value),
    /// `POST /v1/read_only`.
    ReadOnly(Value),
    /// `POST /v1/readback`: verify-only, allowed in read-only mode.
    Readback(Value),
    /// `GET /v1/readback?place=`.
    ReadbackSeen(String),
    /// `POST /v1/places/describe`.
    Describe(Value),
    /// `POST /v1/devices/group`.
    GroupDevices(Value),
    /// `POST /v1/volumes/attach`.
    VolumeAttach(Value),
    /// `POST /v1/volumes/detach`.
    VolumeDetach(Value),
    /// `POST /v1/corrections`.
    Correct(Value),
    /// `POST /v1/corrections/revoke`.
    RevokeCorrection(Value),
    /// A volume's label and custody.
    Volume(VolumeCommand),
    /// Governance: the policy, removals asked by people, the holding area.
    Governed(Governed),
    /// `GET /v1/config`.
    ConfigGet,
    /// `PATCH /v1/config`.
    ConfigPatch(Value),
    /// `GET /v1/conflicts`.
    Conflicts,
    /// `POST /v1/conflicts/preview`.
    ConflictPreview(Value),
    /// `POST /v1/conflicts/resolve`.
    ConflictResolve(Value),
    /// `POST /v1/resume`.
    Resume(Value),
}

/// Who asked, for the events a command causes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meta {
    /// The command's idempotency key.
    pub key: Option<String>,
    /// The person, when given.
    pub person: Option<String>,
}

/// One request to the worker.
pub struct Call {
    /// What is asked.
    pub command: Command,
    /// Who asked.
    pub meta: Meta,
    /// Where the answer goes.
    pub reply: Sender<Result<Value, ApiError>>,
    /// `PENDING`, `STARTED` or `ABANDONED`.
    pub claim: Arc<AtomicU8>,
}

/// A message to the worker.
pub enum Msg {
    /// A request.
    Call(Call),
    /// Stop: close the engine and end.
    Stop,
}

/// Why a job stopped before its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobEnd {
    /// A person cancelled it.
    Cancelled,
    /// The API is stopping; the job is taken up again at the next start.
    Stopping,
}

/// The worker's state.
pub struct Worker {
    pub(crate) engine: Option<Engine>,
    pub(crate) stop: Option<Stop>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) paused: bool,
    pub(crate) read_only: bool,
    pub(crate) attached: Vec<PlaceId>,
    inbox: Receiver<Msg>,
    /// Copies the running job found in doubt, asked to be checked when it ends.
    pub(crate) copy_doubts: Vec<(ObjectId, PlaceId)>,
    last_counts: Value,
}

/// Starts the worker thread, which opens the engine; returns once the engine is open, or
/// stopped for a person.
pub fn spawn(shared: Arc<Shared>) -> Result<(Sender<Msg>, JoinHandle<()>), StartError> {
    let (sender, inbox) = mpsc::channel();
    let (ready, opened) = mpsc::channel::<Result<(), String>>();
    let thread = thread::Builder::new()
        .name("smriti-api-worker".to_owned())
        .spawn(move || {
            let read_only = shared.config.read_only;
            let mut worker = Worker {
                engine: None,
                stop: None,
                shared,
                paused: false,
                read_only,
                attached: Vec::new(),
                inbox,
                copy_doubts: Vec::new(),
                last_counts: Value::Null,
            };
            let opened = worker.open_engine();
            let failed = opened.is_err();
            let _sent = ready.send(opened);
            if !failed {
                worker.started();
                worker.run();
            }
        })
        .map_err(StartError::files("start the worker"))?;
    match opened.recv() {
        Ok(Ok(())) => Ok((sender, thread)),
        Ok(Err(message)) => Err(StartError::Engine(message)),
        Err(_) => Err(StartError::Engine("the worker ended at start".to_owned())),
    }
}

impl Worker {
    /// Opens the engine; a merge stopped for a person is kept, not an error.
    fn open_engine(&mut self) -> Result<(), String> {
        let clock = Box::new(SystemHostClock::new());
        let config = self.engine_config();
        match Engine::open(&config, clock) {
            Ok(engine) => {
                self.attached = self
                    .shared
                    .config
                    .engine
                    .places
                    .iter()
                    .map(|spec| spec.id)
                    .collect();
                self.engine = Some(engine);
                Ok(())
            }
            Err(EngineError::Stopped(stop)) => {
                self.stop = Some(stop);
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Closes the engine and opens it again from its files, as after a resolution.
    pub(crate) fn reopen(&mut self) {
        if let Some(engine) = self.engine.take() {
            let _closed = engine.close();
        }
        self.stop = None;
        let _opened = self.open_engine();
    }

    /// Writes the start event.
    fn started(&mut self) {
        let epoch = self.engine.as_ref().map(|engine| engine.epoch().0);
        let (stream, _, _) = self.shared.events.window();
        let data = json!({ "epoch": epoch, "daemon_version": env!("CARGO_PKG_VERSION"),
            "stream": stream });
        let _seq = self.emit("daemon.started", data, None);
    }

    /// Serves requests and runs the archive's work until told to stop.
    fn run(mut self) {
        while !self.stopping() {
            match self.inbox.recv_timeout(IDLE) {
                Ok(message) => self.take(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.shared.stopping.store(true, Ordering::SeqCst)
                }
            }
            if !self.paused && !self.read_only && !self.stopping() {
                self.background();
            }
        }
        if let Some(engine) = self.engine.take() {
            let _closed = engine.close();
        }
    }

    pub(crate) fn stopping(&self) -> bool {
        self.shared.stopping.load(Ordering::SeqCst)
    }

    /// Takes one message.
    fn take(&mut self, message: Msg) {
        match message {
            Msg::Call(call) => self.serve(call),
            Msg::Stop => self.shared.stopping.store(true, Ordering::SeqCst),
        }
    }

    /// Serves every waiting message; returns at once when none waits.
    fn drain(&mut self) {
        loop {
            match self.inbox.try_recv() {
                Ok(message) => self.take(message),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.shared.stopping.store(true, Ordering::SeqCst);
                    return;
                }
            }
        }
    }

    /// Between two items of job `job`: serves requests, waits while paused, and says whether
    /// the job goes on.
    pub(crate) fn between_items(&mut self, job: u64) -> ControlFlow<JobEnd> {
        loop {
            self.drain();
            if self.stopping() {
                return ControlFlow::Break(JobEnd::Stopping);
            }
            if self.shared.jobs().get(job).is_none_or(|job| job.cancelling) {
                return ControlFlow::Break(JobEnd::Cancelled);
            }
            if !self.paused {
                return ControlFlow::Continue(());
            }
            if let Ok(message) = self.inbox.recv_timeout(IDLE) {
                self.take(message);
            }
        }
    }

    /// Carries out one call, unless its requester gave up first.
    fn serve(&mut self, call: Call) {
        let started =
            call.claim
                .compare_exchange(PENDING, STARTED, Ordering::SeqCst, Ordering::SeqCst);
        if started.is_err() {
            return;
        }
        let result = self.carry(call.command, &call.meta).map(|mut value| {
            let (_, _, last) = self.shared.events.window();
            if let Some(fields) = value.as_object_mut() {
                let _earlier = fields.insert("at_seq".to_owned(), json!(last));
            }
            value
        });
        let _sent = call.reply.send(result);
    }

    /// The archive's own work: open it again after a fault, run it, then the next job.
    fn background(&mut self) {
        if self.engine.is_none() && self.stop.is_none() {
            let _reopened = self.open_engine();
        }
        let ran = self.with_engine(Engine::run_until_idle);
        if ran.is_ok() {
            self.note_counts();
        }
        let next = self.shared.jobs().next_queued();
        if let Some(job) = next {
            self.run_job(job);
        }
    }

    /// Writes `archive.counts` when the counts changed.
    fn note_counts(&mut self) {
        let counts = self.counts();
        if counts != self.last_counts {
            self.last_counts = counts.clone();
            let _seq = self.emit("archive.counts", counts, None);
        }
    }

    /// The engine, or why there is none.
    pub(crate) fn engine(&mut self) -> Result<&mut Engine, ApiError> {
        if let Some(stop) = self.stop {
            return Err(stopped(stop));
        }
        self.engine
            .as_mut()
            .ok_or_else(|| ApiError::new(Code::Unavailable, "the archive is not open"))
    }

    /// The engine for a command that changes the archive: none while paused.
    pub(crate) fn engine_for_change(&mut self) -> Result<&mut Engine, ApiError> {
        if self.paused {
            return Err(ApiError::new(Code::Paused, "the daemon is paused"));
        }
        self.engine()
    }

    /// Runs `work` on the engine, turning its errors into answers.
    pub(crate) fn with_engine<T>(
        &mut self,
        work: impl FnOnce(&mut Engine) -> Result<T, EngineError>,
    ) -> Result<T, ApiError> {
        let result = work(self.engine()?);
        result.map_err(|error| self.engine_error(error))
    }

    /// The answer for an engine error. A fault drops the engine; it opens again from its files.
    pub(crate) fn engine_error(&mut self, error: EngineError) -> ApiError {
        let message = error.to_string();
        match error {
            EngineError::Stopped(stop) => self.stopped_now(stop),
            EngineError::Refused { answer, .. } => answer_error(answer),
            EngineError::Head(_) => {
                self.engine = None;
                ApiError::new(Code::StoppedForPerson, message)
            }
            EngineError::HeadChoiceNotAllowed { .. } => {
                ApiError::new(Code::ConflictChoiceNotAllowed, message)
            }
            EngineError::HeadChanged { .. } => ApiError::new(Code::Busy, message),
            EngineError::Correction(_)
            | EngineError::VolumeAttached(_)
            | EngineError::VolumeNotBlank => ApiError::new(Code::Refused, message),
            EngineError::Labels(_) => ApiError::new(Code::BadRequest, message),
            EngineError::NotAVolume(_) | EngineError::VolumeNotConfigured(_) => {
                ApiError::new(Code::UnknownPlace, message)
            }
            EngineError::VolumeSetting(_) => ApiError::new(Code::ConfigInvalid, message),
            EngineError::Keys(refusal) => key_error(&refusal, message),
            EngineError::Settings(_)
            | EngineError::Place { .. }
            | EngineError::S3 { .. }
            | EngineError::WrongPlace { .. }
            | EngineError::Layout(_)
            | EngineError::Journal(_)
            | EngineError::Home { .. }
            | EngineError::Fault(_)
            | EngineError::Index(_)
            | EngineError::Resolve(_)
            | EngineError::Volume(_)
            | EngineError::VolumeLogUnreadable(_) => self.dropped(message),
            _ => self.dropped(message),
        }
    }

    /// `stopped_for_person`: the merge stopped; the engine is dropped until a person resolves.
    fn stopped_now(&mut self, stop: smriti_core::Stop) -> ApiError {
        self.stop = Some(stop);
        self.engine = None;
        stopped(stop)
    }

    /// `internal`, the engine dropped: it opens again from its files.
    fn dropped(&mut self, message: String) -> ApiError {
        self.engine = None;
        ApiError::new(Code::Internal, message)
    }

    /// Writes an event; a command's event carries its key and person.
    pub(crate) fn emit(
        &self,
        kind: &str,
        mut data: Value,
        meta: Option<&Meta>,
    ) -> Result<u64, ApiError> {
        if let (Some(meta), Some(fields)) = (meta, data.as_object_mut()) {
            let _earlier = fields.insert("idempotency_key".to_owned(), json!(meta.key));
            let _earlier = fields.insert("person".to_owned(), json!(meta.person));
        }
        self.shared
            .events
            .append(kind, data)
            .map_err(|error| ApiError::new(Code::Internal, format!("event not written: {error}")))
    }
}

/// The answer for a merge stopped for a person.
pub fn stopped(stop: Stop) -> ApiError {
    let (kind, number, writer) = match stop {
        Stop::Conflict { number, writer } => ("conflict", number.0, writer),
        Stop::Gap { writer, missing } => ("gap", missing.0, writer),
    };
    let writer = place_text(writer);
    let details = json!({ "stop": { "kind": kind, "number": number, "writer": writer } });
    ApiError::new(
        Code::StoppedForPerson,
        "the journals' merge stopped for a person",
    )
    .with(details)
}

/// Ok for an answer the archive took; the typed error otherwise.
pub fn answer_error(answer: Answer) -> ApiError {
    match answer {
        Answer::Refused(Refused::QueueFull(_) | Refused::JournalBusy) => {
            ApiError::new(Code::Busy, "the archive is full for now")
                .with(json!({ "retry_after_ms": 1000 }))
        }
        Answer::Refused(Refused::OfflineOnly) => ApiError::refused("offline_only"),
        Answer::Refused(Refused::UnknownPlace) => {
            ApiError::new(Code::UnknownPlace, "the archive does not know this place")
        }
        Answer::Refused(refused) => ApiError::refused(&format!("{refused:?}").to_lowercase()),
        Answer::Taken | Answer::AlreadyHad => ApiError::new(Code::Internal, "taken"),
        Answer::Fault(fault) => ApiError::new(Code::Internal, format!("archive fault: {fault:?}")),
    }
}

/// Ok when the archive took the answer.
pub fn taken(answer: Answer) -> Result<(), ApiError> {
    match answer {
        Answer::Taken | Answer::AlreadyHad => Ok(()),
        Answer::Refused(_) | Answer::Fault(_) => Err(answer_error(answer)),
    }
}

/// The answer for a refusal of the key ring: `escrow_missing` while a tenant's key waits for
/// its escrow, `bad_request` for a tenant label that names none, else `key_refused` with the
/// ring's code as `details.reason`.
fn key_error(refusal: &smriti_engine::KeyError, message: String) -> ApiError {
    let reason = refusal.code();
    match reason {
        "escrow_missing" | "tenant_key_missing" => ApiError::new(Code::EscrowMissing, message),
        "tenant_invalid" => ApiError::new(Code::BadRequest, message),
        _ => ApiError::new(Code::KeyRefused, message).with(json!({ "reason": reason })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smriti_engine::{KeyError, TenantName};

    // covers: REQ-API-027
    #[test]
    fn key_refusals_have_their_own_codes() {
        let archive = TenantName::archive();
        let error = KeyError::EscrowMissing(archive);
        assert_eq!(key_error(&error, String::new()).code, Code::EscrowMissing);
        let error = KeyError::TenantInvalid("An Office".to_owned());
        assert_eq!(key_error(&error, String::new()).code, Code::BadRequest);
        let error = KeyError::TenantMismatch {
            object: smriti_core::ObjectId([1; 32]),
            holder: archive,
        };
        let answer = key_error(&error, String::new());
        assert_eq!(answer.code, Code::KeyRefused);
        assert_eq!(answer.details["reason"], "tenant_mismatch");
        assert_eq!(Code::EscrowMissing.name(), "escrow_missing");
        assert!(Code::EscrowMissing.retryable());
    }
}
