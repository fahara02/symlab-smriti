//! `smriti run`: the daemon. It opens the engine under the home lock and loops: run until
//! idle, sleep until the archive's next deadline, repeat. SIGTERM, SIGINT or Ctrl-C ends the
//! sleep; the engine then closes cleanly (it writes the index file) and the lock is let go.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use smriti_engine::{HostClock, SystemHostClock};

use crate::config::Loaded;
use crate::out::{self, CliError, EXIT_OK};
use crate::session;

/// The longest sleep: the daemon looks again at least this often.
const SLEEP_MAX: Duration = Duration::from_secs(60);
/// The shortest sleep, so a deadline just passed does not spin the loop.
const SLEEP_MIN: Duration = Duration::from_millis(20);

/// `smriti run`.
pub fn run(loaded: &Loaded) -> Result<u8, CliError> {
    let stop = stop_signal()?;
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
