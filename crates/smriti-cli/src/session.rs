//! Opening the engine for a command that writes, under the home lock (see `lock`).

use std::path::PathBuf;

use smriti_core::defaults::CHECK_LEAD_MS;
use smriti_engine::{Engine, SystemHostClock};

use crate::config::Loaded;
use crate::lock::HomeLock;
use crate::out::CliError;

/// An engine opened for a command, and the lock it runs under.
pub struct Session {
    /// The engine. Opening it merged the journals and ran until idle.
    pub engine: Engine,
    /// The lock, held while the engine is.
    pub lock: HomeLock,
}

/// Opens the engine with the configuration; with `check_all`, every copy is due for a check.
pub fn open(loaded: &Loaded, check_all: bool) -> Result<Session, CliError> {
    let lock = HomeLock::take(&loaded.engine.home)?;
    let mut config = loaded.engine.clone();
    if check_all {
        config.settings.check_lead_ms = lead_for_all(loaded);
    }
    let engine = Engine::open(&config, Box::new(SystemHostClock::new()))
        .map_err(CliError::engine("open the archive"))?;
    Ok(Session { engine, lock })
}

/// The check lead that makes due now every copy not checked within the last scan pause
/// (`scan_idle_ms`, an hour by default): the shortest age limit of the places less that pause,
/// and at most the longest lead allowed. A copy checked during this run is so not due again
/// within it, and the core goes once through the index, then pauses its check scan.
fn lead_for_all(loaded: &Loaded) -> u64 {
    let settings = &loaded.engine.settings;
    let shortest_age = loaded
        .engine
        .places
        .iter()
        .map(|spec| spec.check_age_ms)
        .min()
        .unwrap_or(CHECK_LEAD_MS.max);
    shortest_age
        .saturating_sub(settings.scan_idle_ms.max(1))
        .min(CHECK_LEAD_MS.max)
}

/// Closes the engine (it runs until idle and writes the index file), then lets the lock go.
pub fn close(session: Session) -> Result<PathBuf, CliError> {
    let Session { engine, lock } = session;
    let index = engine
        .close()
        .map_err(CliError::engine("close the archive"));
    drop(lock);
    index
}
