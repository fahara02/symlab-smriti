//! Idempotency keys: the answer to the first request with a key is kept, on disk, and given
//! again to a later request with the same key and body.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::lines_file::LinesFile;

/// The most characters of a key.
const KEY_CHARS_MAX: usize = 128;

/// A kept answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The key.
    pub key: String,
    /// The SHA-256 of the method, path and body, in hex.
    pub request: String,
    /// The answer's status.
    pub status: u16,
    /// The answer's body.
    pub body: String,
}

/// What a request with a key may do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Claim {
    /// The key is new: carry the command out, then call `finish`.
    New,
    /// The kept answer.
    Replay(Kept),
    /// The key was used with another body.
    Reused,
    /// A request with this key is being carried out now.
    InFlight,
}

struct KeyState {
    kept: BTreeMap<String, Kept>,
    order: VecDeque<String>,
    in_flight: BTreeSet<String>,
    file: LinesFile,
    max: usize,
}

/// The kept answers.
pub struct KeyStore {
    state: Mutex<KeyState>,
}

/// True for a key of 1 to 128 characters of `[A-Za-z0-9._:-]`.
pub fn key_is_valid(key: &str) -> bool {
    let fits = |character: char| character.is_ascii_alphanumeric() || "._:-".contains(character);
    !key.is_empty() && key.chars().count() <= KEY_CHARS_MAX && key.chars().all(fits)
}

impl KeyStore {
    /// Opens the kept answers at `path`, keeping at most `max`.
    pub fn open(path: &Path, max: usize) -> io::Result<KeyStore> {
        let (file, lines) = LinesFile::open(path)?;
        let mut state = KeyState {
            kept: BTreeMap::new(),
            order: VecDeque::new(),
            in_flight: BTreeSet::new(),
            file,
            max: max.max(1),
        };
        for kept in lines
            .iter()
            .filter_map(|line| serde_json::from_str::<Kept>(line).ok())
        {
            state.order.push_back(kept.key.clone());
            let _earlier = state.kept.insert(kept.key.clone(), kept);
        }
        state.forget_oldest();
        Ok(KeyStore {
            state: Mutex::new(state),
        })
    }

    /// What a request with `key` and request hash `request` may do.
    pub fn claim(&self, key: &str, request: &str) -> Claim {
        let mut state = self.lock();
        if let Some(kept) = state.kept.get(key) {
            if kept.request == request {
                return Claim::Replay(kept.clone());
            }
            return Claim::Reused;
        }
        if !state.in_flight.insert(key.to_owned()) {
            return Claim::InFlight;
        }
        Claim::New
    }

    /// Ends a claim: keeps the answer, or lets the key go when `kept` is none (the command was
    /// not carried out, or may succeed when sent again).
    pub fn finish(&self, key: &str, kept: Option<Kept>) -> io::Result<()> {
        let mut state = self.lock();
        let _was = state.in_flight.remove(key);
        let Some(kept) = kept else {
            return Ok(());
        };
        state.file.append(&serde_json::to_string(&kept)?)?;
        state.order.push_back(kept.key.clone());
        let _earlier = state.kept.insert(kept.key.clone(), kept);
        state.forget_oldest();
        state.compact()
    }

    fn lock(&self) -> MutexGuard<'_, KeyState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl KeyState {
    fn forget_oldest(&mut self) {
        while self.order.len() > self.max {
            if let Some(key) = self.order.pop_front() {
                let _gone = self.kept.remove(&key);
            }
        }
    }

    /// Rewrites the file once it holds about twice the kept answers.
    fn compact(&mut self) -> io::Result<()> {
        if self.file.lines() <= self.max.saturating_mul(2) {
            return Ok(());
        }
        let lines = self
            .order
            .iter()
            .filter_map(|key| self.kept.get(key))
            .map(serde_json::to_string)
            .collect::<Result<Vec<String>, serde_json::Error>>()?;
        self.file.rewrite(&lines)
    }
}
