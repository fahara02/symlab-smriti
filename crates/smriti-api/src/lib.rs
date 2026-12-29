//! # smriti-api
//!
//! The control API of the Smriti daemon, as `docs/control-api.md` states it: HTTP/1.1 and
//! JSON on a unix socket (or loopback TCP), a bearer token read from a file, idempotent
//! commands, jobs with per-item results, and an event stream with a resumable cursor.
//!
//! [`Server::start`] reads the token, opens the API's own files in `<home>/api` (events, kept
//! answers, jobs, holds), opens the engine in a worker thread that alone drives it, binds the
//! listener and serves until [`Server::stop`].

mod certificates;
mod changes;
mod config;
mod conflicts;
mod copy_checks;
mod error;
mod events;
mod fetch;
mod governance;
mod holds;
mod http;
mod ids;
mod job_run;
mod jobs;
mod keys;
mod lines_file;
mod live_config;
mod media;
mod read_only;
mod readback;
mod reads;
mod records;
mod routes;
mod server;
mod token;
mod upload;
mod volumes;
mod worker;

pub use config::{
    ApiConfig, EVENTS_KEPT_DEFAULT, KEYS_KEPT_DEFAULT, Listen, RetentionRule, StartError,
};
pub use error::{ApiError, Code};
pub use ids::{object_text, parse_object, parse_place, place_text};
pub use server::{Listening, Server};
