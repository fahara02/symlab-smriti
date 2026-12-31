//! What the control API is started with, and why it may not start.

use std::fmt;
use std::io;
use std::path::PathBuf;

use smriti_engine::EngineConfig;

/// Events kept by default.
pub const EVENTS_KEPT_DEFAULT: usize = 100_000;
/// Idempotency keys kept by default.
pub const KEYS_KEPT_DEFAULT: usize = 65_536;

/// Where the API listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listen {
    /// A unix socket at this path (unix only).
    Unix(PathBuf),
    /// Loopback TCP on this port; 0 lets the system choose.
    Loopback(u16),
}

/// What the API is started with.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApiConfig {
    /// The engine it drives; its home folder also holds the API's own files.
    pub engine: EngineConfig,
    /// Where it listens.
    pub listen: Listen,
    /// The file holding the token.
    pub token_file: PathBuf,
    /// Offered files must lie under one of these.
    pub offer_roots: Vec<PathBuf>,
    /// Fetch destinations must lie under one of these.
    pub fetch_roots: Vec<PathBuf>,
    /// Events kept; older ones are dropped from the front. At least 1.
    pub events_kept: usize,
    /// Idempotency keys kept. At least 1.
    pub keys_kept: usize,
    /// True to start in read-only mode: reads served, every change refused, no work of the
    /// daemon's own (`POST /v1/read_only` turns it off or on again).
    pub read_only: bool,
    /// The operator's signing key for removal certificates (32 bytes of seed, as the engine
    /// reads it), never on a place; none: issuing answers `certificate_key_unfit`.
    pub certificate_key: Option<PathBuf>,
    /// Retention by label: an object offered with a rule's label is kept for its days, set
    /// journaled at offer time (the first rule that matches).
    pub retention_rules: Vec<RetentionRule>,
}

impl ApiConfig {
    /// The defaults: on unix a socket `<home>/api.sock`, elsewhere loopback TCP on a port the
    /// system chooses; the token at `<home>/api.token`; no roots.
    pub fn new(engine: EngineConfig) -> ApiConfig {
        let listen = if cfg!(unix) {
            Listen::Unix(engine.home.join("api.sock"))
        } else {
            Listen::Loopback(0)
        };
        ApiConfig {
            token_file: engine.home.join("api.token"),
            engine,
            listen,
            offer_roots: Vec::new(),
            fetch_roots: Vec::new(),
            events_kept: EVENTS_KEPT_DEFAULT,
            keys_kept: KEYS_KEPT_DEFAULT,
            read_only: false,
            certificate_key: None,
            retention_rules: Vec::new(),
        }
    }

    /// The folder of the API's own files: events, kept answers, jobs and holds.
    pub fn api_folder(&self) -> PathBuf {
        self.engine.home.join("api")
    }
}

/// Why the API did not start.
#[derive(Debug)]
#[non_exhaustive]
pub enum StartError {
    /// The token file is missing or not fit.
    Token {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        reason: &'static str,
    },
    /// One of the API's own files failed.
    Files {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
    /// The socket could not be bound.
    Listen(io::Error),
    /// The engine did not open; what it said.
    Engine(String),
}

impl StartError {
    /// Wraps an error of the API's own files with what was being done.
    pub fn files(operation: &'static str) -> impl FnOnce(io::Error) -> StartError {
        move |error| StartError::Files { operation, error }
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::Token { path, reason } => {
                write!(formatter, "token file {}: {reason}", path.display())
            }
            StartError::Files { operation, error } => write!(formatter, "{operation}: {error}"),
            StartError::Listen(error) => write!(formatter, "listen: {error}"),
            StartError::Engine(error) => write!(formatter, "engine: {error}"),
        }
    }
}

impl std::error::Error for StartError {}

/// A retention rule: objects with this label are kept this many days from their offer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionRule {
    /// The label's key.
    pub key: String,
    /// The label's value.
    pub value: String,
    /// The days kept.
    pub days: u64,
}
