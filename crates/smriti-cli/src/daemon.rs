//! `smriti run`: the daemon. It opens the engine under the home lock and loops: run until
//! idle, sleep until the archive's next deadline, repeat. SIGTERM, SIGINT or Ctrl-C ends the
//! sleep; the engine then closes cleanly (it writes the index file) and the lock is let go.
//! With an `[api]` table in the file it serves the control API instead (docs/control-api.md),
//! whose worker carries out the archive's work the same way.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use smriti_api::{ApiConfig, Listen, Server};
use smriti_engine::{HostClock, SystemHostClock};

use crate::config::{ApiSettings, Loaded};
use crate::lock::HomeLock;
use crate::out::{self, CliError, EXIT_OK};
use crate::session;

/// The longest sleep: the daemon looks again at least this often.
const SLEEP_MAX: Duration = Duration::from_secs(60);
/// The shortest sleep, so a deadline just passed does not spin the loop.
const SLEEP_MIN: Duration = Duration::from_millis(20);

/// `smriti run`.
pub fn run(loaded: &Loaded) -> Result<u8, CliError> {
    let stop = stop_signal()?;
    if let Some(api) = &loaded.api {
        return serve(loaded, api, &stop);
    }
    let clock = SystemHostClock::new();
    let mut session = session::open(loaded, false)?;
    out::line(&format!(
        "smriti running: {} places, home {}; SIGTERM or Ctrl-C stops",
        loaded.places.len(),
        loaded.engine.home.display()
    ));
    let mut rounds: u64 = 0;
    loop {
        session
            .engine
            .run_until_idle()
            .map_err(CliError::engine("run"))?;
        rounds = rounds.saturating_add(1);
        let deadline = session.engine.next_deadline().map(|deadline| deadline.0);
        let sleep = sleep_until(deadline, clock.now_ms());
        match stop.recv_timeout(sleep) {
            Err(RecvTimeoutError::Timeout) => {}
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    let wishes = session.engine.report().wishes;
    let _index = session::close(session)?;
    out::line(&format!(
        "smriti stopped cleanly after {rounds} rounds and {wishes} wishes"
    ));
    Ok(EXIT_OK)
}

/// Serves the control API under the home lock until a stop signal.
fn serve(loaded: &Loaded, api: &ApiSettings, stop: &Receiver<()>) -> Result<u8, CliError> {
    let _lock = HomeLock::take(&loaded.engine.home)?;
    let mut config = ApiConfig::new(loaded.engine.clone());
    if let Some(port) = api.port {
        config.listen = Listen::Loopback(port);
    } else if let Some(socket) = &api.socket {
        config.listen = Listen::Unix(socket.clone());
    }
    if let Some(token) = &api.token_file {
        config.token_file = token.clone();
    }
    config.offer_roots = api.offer_roots.clone();
    config.fetch_roots = api.fetch_roots.clone();
    config.read_only = api.read_only;
    config.certificate_key = api.certificate_key.clone();
    config.retention_rules = api
        .retention
        .iter()
        .map(|(key, value, days)| smriti_api::RetentionRule {
            key: key.clone(),
            value: value.clone(),
            days: *days,
        })
        .collect();
    let server = Server::start(config)
        .map_err(|error| CliError::failed(format!("the control API did not start: {error:?}")))?;
    out::line(&format!(
        "smriti serving the control API: {} places, home {}; SIGTERM or Ctrl-C stops",
        loaded.places.len(),
        loaded.engine.home.display()
    ));
    let _signal = stop.recv();
    server.stop();
    out::line("smriti stopped cleanly");
    Ok(EXIT_OK)
}

/// A channel that receives once SIGTERM, SIGINT or Ctrl-C arrives.
fn stop_signal() -> Result<Receiver<()>, CliError> {
    let (sender, receiver) = mpsc::channel();
    ctrlc::set_handler(move || {
        let _sent = sender.send(());
    })
    .map_err(|error| CliError::failed(format!("cannot catch signals: {error}")))?;
    Ok(receiver)
}

/// The sleep until `deadline`, in milliseconds since 1970, from `now`; bounded both ways.
fn sleep_until(deadline: Option<u64>, now: u64) -> Duration {
    deadline.map_or(SLEEP_MAX, |deadline| {
        Duration::from_millis(deadline.saturating_sub(now)).clamp(SLEEP_MIN, SLEEP_MAX)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-CLI-009
    #[test]
    fn the_daemon_sleeps_to_the_next_deadline_within_bounds() {
        assert_eq!(sleep_until(None, 5), SLEEP_MAX);
        assert_eq!(sleep_until(Some(1_000), 5_000), SLEEP_MIN);
        assert_eq!(sleep_until(Some(6_000), 5_000), Duration::from_secs(1));
        assert_eq!(sleep_until(Some(u64::MAX), 0), SLEEP_MAX);
    }
}
