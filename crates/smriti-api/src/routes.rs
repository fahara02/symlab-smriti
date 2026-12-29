//! From a request to its answer: the token check, reserved endpoints, the idempotency keys,
//! the reads answered here, and the calls to the worker.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::{ApiError, Code};
use crate::http::{Request, Response};
use crate::ids::{hex, parse_object};
use crate::keys::{Claim, Kept, key_is_valid};
use crate::records::Filter;
use crate::worker::{
    ABANDONED, Call, Command, Governed, Meta, Msg, PENDING, Shared, VolumeCommand,
};

/// How long a request waits for the worker to start it.
const START_WAIT: Duration = Duration::from_secs(30);
/// The longest long poll.
const WAIT_MS_MAX: u64 = 60_000;

/// Endpoints reserved in this version, and their features.
const RESERVED: &[(&str, &str, &str)] = &[
    ("GET", "/v1/events/stream", "events_sse"),
    ("POST", "/v1/query/at_risk", "at_risk"),
    ("GET", "/v1/status/by_label", "labels"),
    ("POST", "/v1/query/below_target", "labels"),
    ("GET", "/v1/query/oldest_check", "labels"),
    ("POST", "/v1/labels/set", "labels"),
    ("POST", "/v1/places", "places_live"),
    ("POST", "/v1/places/add", "places_s3"),
    ("POST", "/v1/places/encryption", "encryption"),
    ("GET", "/v1/head", "head_anchor"),
    ("POST", "/v1/jobs/settings", "job_priorities"),
    ("POST", "/v1/drill", "drill"),
    ("POST", "/v1/retention/apply", "retention"),
    ("POST", "/v1/views", "views"),
    ("POST", "/v1/share-lock", "share_lock"),
    ("GET", "/v1/health", "health_gate"),
    ("GET", "/v1/telemetry", "telemetry"),
];

/// What makes a command from its body.
type MakeCommand = fn(Value) -> Command;

/// Commands: their paths and what they ask of the worker.
const COMMANDS: &[(&str, MakeCommand)] = &[
    ("/v1/offer", Command::Offer),
    ("/v1/adopt", Command::Adopt),
    ("/v1/places/attach", Command::Attach),
    ("/v1/places/detach", Command::Detach),
    ("/v1/holds/set", Command::HoldSet),
    ("/v1/holds/release", Command::HoldRelease),
    ("/v1/removals/approve", Command::Approve),
    ("/v1/fetch", Command::Fetch),
    ("/v1/jobs/cancel", Command::Cancel),
    ("/v1/pause", Command::Pause),
    ("/v1/resume", Command::Resume),
    ("/v1/read_only", Command::ReadOnly),
    ("/v1/readback", Command::Readback),
    ("/v1/places/describe", Command::Describe),
    ("/v1/devices/group", Command::GroupDevices),
    ("/v1/volumes/attach", Command::VolumeAttach),
    ("/v1/volumes/detach", Command::VolumeDetach),
    ("/v1/corrections", Command::Correct),
    ("/v1/corrections/revoke", Command::RevokeCorrection),
    ("/v1/volumes/label", |body| {
        Command::Volume(VolumeCommand::Label(body))
    }),
    ("/v1/volumes/checkout", |body| {
        Command::Volume(VolumeCommand::CheckOut(body))
    }),
    ("/v1/volumes/checkin", |body| {
        Command::Volume(VolumeCommand::CheckIn(body))
    }),
    ("/v1/volumes/location", |body| {
        Command::Volume(VolumeCommand::Location(body))
    }),
    ("/v1/volumes/custodian", |body| {
        Command::Volume(VolumeCommand::Custodian(body))
    }),
    ("/v1/policy", |body| {
        Command::Governed(Governed::PolicySet(body))
    }),
    ("/v1/policy/unreachable_override", |body| {
        Command::Governed(Governed::AllowUnreachable(body))
    }),
    ("/v1/removals/request", |body| {
        Command::Governed(Governed::Request(body))
    }),
    ("/v1/removals/cancel", |body| {
        Command::Governed(Governed::Cancel(body))
    }),
    ("/v1/removals/purge_due", |body| {
        Command::Governed(Governed::PurgeDue(body))
    }),
    ("/v1/retention/set", |body| {
        Command::Governed(Governed::Retention(body))
    }),
    ("/v1/certificates/issue", |body| {
        Command::Governed(Governed::Issue(body))
    }),
    ("/v1/policy/setting", |body| {
        Command::Governed(Governed::Setting(body))
    }),
    ("/v1/conflicts/resolve", Command::ConflictResolve),
];

/// Paths answered to `GET`.
const READS: &[&str] = &[
    "/v1/status",
    "/v1/places",
    "/v1/objects",
    "/v1/events",
    "/v1/holds",
    "/v1/jobs",
    "/v1/conflicts",
    "/v1/config",
    "/v1/volumes/custody",
    "/v1/policy",
    "/v1/due",
    "/v1/readback",
    "/v1/certificates",
];

/// The answer to one request.
pub fn answer(shared: &Arc<Shared>, sender: &Sender<Msg>, request: &Request) -> Response {
    if !shared.token.admits(request.header("authorization")) {
        return error_response(&ApiError::new(Code::Unauthorized, "token missing or wrong"));
    }
    if let Some(feature) = reserved(request) {
        return error_response(&ApiError::not_built(feature));
    }
    let method = request.method.as_str();
    let path = request.path.as_str();
    let command = COMMANDS.iter().find(|(known, _)| *known == path);
    let result = match (method, command) {
        ("POST", Some((_, make))) => return command_response(shared, sender, request, *make),
        ("PATCH", None) if path == "/v1/config" => {
            return command_response(shared, sender, request, Command::ConfigPatch);
        }
        ("POST", None) if path == "/v1/certificates/verify" => {
            body_object(request).and_then(crate::certificates::verify)
        }
        ("POST", None) if path == "/v1/query" => body_object(request)
            .and_then(|body| call(sender, Command::Query(body), Meta::default())),
        ("POST", None) if path == "/v1/conflicts/preview" => body_object(request)
            .and_then(|body| call(sender, Command::ConflictPreview(body), Meta::default())),
        ("GET", None) => read(shared, sender, request),
        // A path that is both a command (POST) and a read (GET), such as the policy.
        ("GET", Some(_)) if READS.contains(&path) => read(shared, sender, request),
        _ if command.is_some() || READS.contains(&path) || path == "/v1/query" => Err(
            ApiError::new(Code::MethodNotAllowed, "wrong method for this path"),
        ),
        _ => Err(ApiError::new(Code::NotFound, "no such endpoint")),
    };
    to_response(result)
}

/// The feature of a reserved endpoint.
fn reserved(request: &Request) -> Option<&'static str> {
    let method = request.method.as_str();
    let path = request.path.as_str();
    RESERVED
        .iter()
        .find(|(known_method, known_path, _)| *known_method == method && *known_path == path)
        .map(|(_, _, feature)| *feature)
}

/// `GET /v1/objects`: a page of object ids, by state and label.
fn objects(sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    let filter = request.query("state").unwrap_or("all");
    let filter = Filter::parse(filter).ok_or_else(|| ApiError::field("state", "unknown"))?;
    let limit = number(request, "limit", 100, (1, 1_000))?;
    let page = crate::worker::ObjectsPage {
        filter,
        label: request.query("label").map(label_pair).transpose()?,
        after: request.query("after").map(str::to_owned),
        limit: usize::try_from(limit).unwrap_or(usize::MAX),
    };
    call(sender, Command::Objects(page), Meta::default())
}

/// A `label=key:value` query value, percent-decoded.
fn label_pair(text: &str) -> Result<(String, String), ApiError> {
    let decoded = percent_decoded(text).ok_or_else(|| ApiError::field("label", "key:value"))?;
    let (key, value) = decoded
        .split_once(':')
        .filter(|(key, value)| !key.is_empty() && !value.is_empty())
        .ok_or_else(|| ApiError::field("label", "key:value"))?;
    Ok((key.to_owned(), value.to_owned()))
}

/// A query value with its `%XX` escapes and `+` decoded; `None` when not UTF-8 or malformed.
fn percent_decoded(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        match byte {
            b'%' => {
                let high = char::from(rest.next()?).to_digit(16)?;
                let low = char::from(rest.next()?).to_digit(16)?;
                bytes.push(u8::try_from(high.checked_mul(16)?.checked_add(low)?).ok()?);
            }
            b'+' => bytes.push(b' '),
            other => bytes.push(other),
        }
    }
    String::from_utf8(bytes).ok()
}

/// The answers to `GET`.
fn read(shared: &Arc<Shared>, sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    match request.path.as_str() {
        "/v1/status" => call(sender, Command::Status, Meta::default()),
        "/v1/places" => call(sender, Command::Places, Meta::default()),
        "/v1/policy" => call(
            sender,
            Command::Governed(Governed::PolicyGet),
            Meta::default(),
        ),
        "/v1/volumes/custody" => custody(sender, request),
        "/v1/due" => due(sender, request),
        "/v1/readback" => readback(sender, request),
        "/v1/certificates" => certificates(sender, request),
        "/v1/conflicts" => call(sender, Command::Conflicts, Meta::default()),
        "/v1/config" => call(sender, Command::ConfigGet, Meta::default()),
        "/v1/objects" => objects(sender, request),
        "/v1/events" => events(shared, request),
        "/v1/holds" => holds(shared, request),
        "/v1/jobs" => jobs(shared, request),
        path => match path.strip_prefix("/v1/jobs/") {
            Some(number) => job(shared, number),
            None => Err(ApiError::new(Code::NotFound, "no such endpoint")),
        },
    }
}

/// `GET /v1/certificates?object=`.
fn certificates(sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    let object = request
        .query("object")
        .ok_or_else(|| ApiError::field("object", "required"))?
        .to_owned();
    call(
        sender,
        Command::Governed(Governed::Certificates(object)),
        Meta::default(),
    )
}

/// `GET /v1/readback?place=`.
fn readback(sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    let place = request
        .query("place")
        .ok_or_else(|| ApiError::field("place", "required"))?
        .to_owned();
    call(sender, Command::ReadbackSeen(place), Meta::default())
}

/// `GET /v1/due?today_ms=`.
fn due(sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    let today = request.query("today_ms").and_then(|text| text.parse().ok());
    call(
        sender,
        Command::Governed(Governed::Due(today)),
        Meta::default(),
    )
}

/// `GET /v1/volumes/custody?place=`.
fn custody(sender: &Sender<Msg>, request: &Request) -> Result<Value, ApiError> {
    let place = request
        .query("place")
        .ok_or_else(|| ApiError::field("place", "required"))?
        .to_owned();
    call(
        sender,
        Command::Volume(VolumeCommand::Custody(place)),
        Meta::default(),
    )
}

/// A number from the query, with its default and bounds.
fn number(
    request: &Request,
    name: &str,
    default: u64,
    (low, high): (u64, u64),
) -> Result<u64, ApiError> {
    let Some(text) = request.query(name) else {
        return Ok(default);
    };
    text.parse::<u64>()
        .ok()
        .filter(|value| (low..=high).contains(value))
        .ok_or_else(|| ApiError::field(name, format!("a number from {low} to {high}")))
}

fn events(shared: &Arc<Shared>, request: &Request) -> Result<Value, ApiError> {
    let after = number(request, "after", 0, (0, u64::MAX))?;
    let limit = number(request, "limit", 500, (1, 1_000))?;
    let wait = number(request, "wait_ms", 30_000, (0, WAIT_MS_MAX))?;
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let page = shared
        .events
        .read(after, limit, Duration::from_millis(wait))?;
    Ok(
        json!({ "stream": page.stream, "events": page.events, "last_seq": page.last_seq,
        "oldest_seq": page.oldest_seq }),
    )
}

/// A cursor `<mark><number>`; 0 when none is given.
fn cursor(request: &Request, mark: char) -> Result<u64, ApiError> {
    let Some(text) = request.query("after") else {
        return Ok(0);
    };
    text.strip_prefix(mark)
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| ApiError::field("after", "the cursor is not one this list gave"))
}

fn holds(shared: &Arc<Shared>, request: &Request) -> Result<Value, ApiError> {
    let after = cursor(request, 'h')?;
    let limit = usize::try_from(number(request, "limit", 100, (1, 1_000))?).unwrap_or(usize::MAX);
    let object = request.query("object");
    if object.is_some_and(|object| parse_object(object).is_none()) {
        return Err(ApiError::field("object", "not an object id"));
    }
    let holds = shared.holds().list(object, after, limit);
    let next = holds
        .last()
        .filter(|_| holds.len() == limit)
        .map(|hold| format!("h{}", hold.hold));
    Ok(json!({ "holds": holds, "next": next }))
}

fn jobs(shared: &Arc<Shared>, request: &Request) -> Result<Value, ApiError> {
    let after = cursor(request, 'j')?;
    let limit = usize::try_from(number(request, "limit", 100, (1, 1_000))?).unwrap_or(usize::MAX);
    let table = shared.jobs();
    let jobs: Vec<Value> = table
        .list(after, limit)
        .into_iter()
        .map(|job| job.to_json())
        .collect();
    let last = table.list(after, limit).last().map(|job| job.job);
    let next = last
        .filter(|_| jobs.len() == limit)
        .map(|job| format!("j{job}"));
    Ok(json!({ "jobs": jobs, "next": next }))
}

fn job(shared: &Arc<Shared>, number: &str) -> Result<Value, ApiError> {
    let unknown = || ApiError::new(Code::UnknownJob, "no such job");
    let number: u64 = number.parse().map_err(|_| unknown())?;
    shared
        .jobs()
        .get(number)
        .map(|job| job.to_json())
        .ok_or_else(unknown)
}

/// The body as a JSON object; an empty body is `{}`.
fn body_object(request: &Request) -> Result<Value, ApiError> {
    if request.body.is_empty() {
        return Ok(json!({}));
    }
    let body: Value = serde_json::from_slice(&request.body).map_err(|error| {
        ApiError::new(Code::BadRequest, format!("the body is not JSON: {error}"))
    })?;
    if !body.is_object() {
        return Err(ApiError::new(
            Code::BadRequest,
            "the body is not a JSON object",
        ));
    }
    Ok(body)
}

/// A command: its key checked, its kept answer given again, or carried out and kept.
pub(crate) fn command_response(
    shared: &Arc<Shared>,
    sender: &Sender<Msg>,
    request: &Request,
    make: MakeCommand,
) -> Response {
    let Some(key) = request.header("idempotency-key") else {
        return error_response(&ApiError::new(
            Code::IdempotencyKeyMissing,
            "no Idempotency-Key",
        ));
    };
    if !key_is_valid(key) {
        return error_response(&ApiError::field(
            "Idempotency-Key",
            "1 to 128 of [A-Za-z0-9._:-]",
        ));
    }
    let hash = request_hash(request);
    match shared.keys.claim(key, &hash) {
        Claim::Replay(kept) => Response {
            status: kept.status,
            body: kept.body,
            replay: true,
        },
        Claim::Reused => error_response(&ApiError::new(
            Code::IdempotencyKeyReused,
            "this key was used with another body",
        )),
        Claim::InFlight => {
            error_response(&ApiError::new(Code::Busy, "this key is being carried out"))
        }
        Claim::New => carry_new(shared, sender, request, (key, hash, make)),
    }
}

/// The SHA-256 of a request's method, path and body.
fn request_hash(request: &Request) -> String {
    let mut seen = request.method.clone().into_bytes();
    seen.extend_from_slice(request.path.as_bytes());
    seen.push(b'\n');
    seen.extend_from_slice(&request.body);
    hex(&smriti_store::sha256_bytes(&seen))
}

/// Carries out a command whose key is new, and keeps its answer unless it may succeed later.
fn carry_new(
    shared: &Arc<Shared>,
    sender: &Sender<Msg>,
    request: &Request,
    (key, hash, make): (&str, String, MakeCommand),
) -> Response {
    let result = body_object(request).and_then(|body| {
        let person = body
            .get("person")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let meta = Meta {
            key: Some(key.to_owned()),
            person,
        };
        call(sender, make(body), meta)
    });
    let keep = result
        .as_ref()
        .err()
        .is_none_or(|error| !error.code.retryable());
    let response = to_response(result);
    let kept = keep.then(|| Kept {
        key: key.to_owned(),
        request: hash,
        status: response.status,
        body: response.body.clone(),
    });
    let _stored = shared.keys.finish(key, kept);
    response
}

/// Asks the worker and waits for its answer. A call not started within 30 seconds is given up
/// and answered `busy`; it is then never carried out.
fn call(sender: &Sender<Msg>, command: Command, meta: Meta) -> Result<Value, ApiError> {
    let unavailable = || ApiError::new(Code::Unavailable, "the daemon is stopping");
    let (reply, answer) = mpsc::channel();
    let claim = Arc::new(AtomicU8::new(PENDING));
    let message = Msg::Call(Call {
        command,
        meta,
        reply,
        claim: Arc::clone(&claim),
    });
    sender.send(message).map_err(|_| unavailable())?;
    match answer.recv_timeout(START_WAIT) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout) => {
            let gave_up =
                claim.compare_exchange(PENDING, ABANDONED, Ordering::SeqCst, Ordering::SeqCst);
            if gave_up.is_ok() {
                let busy =
                    ApiError::new(Code::Busy, "the daemon did not start the request in 30 s");
                return Err(busy.with(json!({ "retry_after_ms": 5_000 })));
            }
            answer.recv().unwrap_or_else(|_| Err(unavailable()))
        }
        Err(RecvTimeoutError::Disconnected) => Err(unavailable()),
    }
}

fn to_response(result: Result<Value, ApiError>) -> Response {
    match result {
        Ok(value) => Response {
            status: 200,
            body: value.to_string(),
            replay: false,
        },
        Err(error) => error_response(&error),
    }
}

/// The answer for an error.
pub fn error_response(error: &ApiError) -> Response {
    Response {
        status: error.code.status(),
        body: error.body().to_string(),
        replay: false,
    }
}
