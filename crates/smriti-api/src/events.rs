//! The event stream: numbered from 1 without holes, never renumbered, kept on disk across
//! restarts, the last `kept` of them answered. A cursor outside the kept window is a typed
//! error, never a partial list.

use std::collections::VecDeque;
use std::io;
use std::path::Path;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::error::{ApiError, Code};
use crate::ids;
use crate::lines_file::LinesFile;

/// The present moment in milliseconds since 1970.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A fresh UUID from the moment, the process and `salt`.
pub fn fresh_uuid(salt: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let seed = format!("{nanos}-{}-{salt}", std::process::id());
    let digest = smriti_store::sha256_bytes(seed.as_bytes());
    let bytes = <[u8; 16]>::try_from(digest.get(..16).unwrap_or_default()).unwrap_or([0; 16]);
    ids::place_text(smriti_core::PlaceId(bytes))
}

/// One page of events.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The stream's id.
    pub stream: String,
    /// The events, ascending and consecutive.
    pub events: Vec<Value>,
    /// The last number written.
    pub last_seq: u64,
    /// The oldest number kept.
    pub oldest_seq: u64,
}

struct LogState {
    stream: String,
    events: VecDeque<Value>,
    last_seq: u64,
    kept: usize,
    file: LinesFile,
}

impl LogState {
    /// The oldest number kept; one past the last when none is kept.
    fn oldest(&self) -> u64 {
        self.events
            .front()
            .and_then(seq_of)
            .unwrap_or_else(|| self.last_seq.saturating_add(1))
    }

    /// The cursor's error, if it is outside the window.
    fn check(&self, after: u64) -> Result<(), ApiError> {
        let oldest = self.oldest();
        let reason = if after > self.last_seq {
            "ahead"
        } else if after.saturating_add(1) < oldest {
            "older"
        } else {
            return Ok(());
        };
        let message = format!("cursor {after} is not in the kept window {oldest}..");
        let details = json!({ "reason": reason, "oldest_seq": oldest,
            "last_seq": self.last_seq, "stream": self.stream });
        Err(ApiError::new(Code::CursorTooOld, message).with(details))
    }

    /// Keeps at most `kept` events, and the file at most about twice that.
    fn trim(&mut self) -> io::Result<()> {
        while self.events.len() > self.kept {
            let _dropped = self.events.pop_front();
        }
        if self.file.lines() <= self.kept.saturating_mul(2).saturating_add(1) {
            return Ok(());
        }
        let mut lines = vec![json!({ "stream": self.stream }).to_string()];
        lines.extend(self.events.iter().map(Value::to_string));
        self.file.rewrite(&lines)
    }
}

fn seq_of(event: &Value) -> Option<u64> {
    event.get("seq")?.as_u64()
}

/// The event stream.
pub struct EventLog {
    state: Mutex<LogState>,
    arrived: Condvar,
}

impl EventLog {
    /// Opens the stream kept at `path`, or starts a new one with a new id.
    pub fn open(path: &Path, kept: usize) -> io::Result<EventLog> {
        let (mut file, lines) = LinesFile::open(path)?;
        let mut lines = lines.into_iter();
        let stream = lines
            .next()
            .and_then(|line| serde_json::from_str::<Value>(&line).ok())
            .and_then(|header| Some(header.get("stream")?.as_str()?.to_owned()));
        let stream = match stream {
            Some(stream) => stream,
            None => {
                let stream = fresh_uuid(&path.display().to_string());
                file.rewrite(&[json!({ "stream": stream }).to_string()])?;
                stream
            }
        };
        let mut state = LogState {
            stream,
            events: VecDeque::new(),
            last_seq: 0,
            kept: kept.max(1),
            file,
        };
        for event in lines.filter_map(|line| serde_json::from_str::<Value>(&line).ok()) {
            let fits = seq_of(&event).filter(|seq| {
                state.events.is_empty() || { *seq == state.last_seq.saturating_add(1) }
            });
            if let Some(seq) = fits {
                state.last_seq = seq;
                state.events.push_back(event);
            }
        }
        state.trim()?;
        let arrived = Condvar::new();
        Ok(EventLog {
            state: Mutex::new(state),
            arrived,
        })
    }

    /// Writes one event and returns its number.
    pub fn append(&self, kind: &str, data: Value) -> io::Result<u64> {
        let mut state = self.lock();
        let seq = state.last_seq.saturating_add(1);
        let event = json!({ "seq": seq, "at_ms": now_ms(), "kind": kind, "data": data });
        state.file.append(&event.to_string())?;
        state.last_seq = seq;
        state.events.push_back(event);
        state.trim()?;
        drop(state);
        self.arrived.notify_all();
        Ok(seq)
    }

    /// The events after `after`, at most `limit`, waiting up to `wait` for the first.
    pub fn read(&self, after: u64, limit: usize, wait: Duration) -> Result<Page, ApiError> {
        let mut state = self.lock();
        state.check(after)?;
        if after == state.last_seq && !wait.is_zero() {
            state = self
                .arrived
                .wait_timeout_while(state, wait, |state| state.last_seq == after)
                .map_or_else(|poisoned| poisoned.into_inner().0, |(state, _)| state);
            state.check(after)?;
        }
        let oldest = state.oldest();
        let skip = after.saturating_add(1).saturating_sub(oldest);
        let events = state
            .events
            .iter()
            .skip(usize::try_from(skip).unwrap_or(usize::MAX))
            .take(limit)
            .cloned()
            .collect();
        Ok(Page {
            stream: state.stream.clone(),
            events,
            last_seq: state.last_seq,
            oldest_seq: oldest,
        })
    }

    /// The stream's id, the oldest number kept and the last number written.
    pub fn window(&self) -> (String, u64, u64) {
        let state = self.lock();
        (state.stream.clone(), state.oldest(), state.last_seq)
    }

    fn lock(&self) -> MutexGuard<'_, LogState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
