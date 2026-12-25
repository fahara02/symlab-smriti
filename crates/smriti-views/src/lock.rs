//! A lock on a shared folder, so that one engine at a time changes the views there.
//!
//! - It is created with a no-replace create (`O_EXCL`), holding the host, the run and a
//!   renewal count, and renewed on a period.
//! - A lock not renewed for `stale_after`, judged by the share's own clock (the lock file's
//!   modification time against a probe file's, written on the same share), is taken over
//!   under a takeover guard (itself created with a no-replace create): the guard's holder reads
//!   the lock again, removes it only if it is still the very lock judged stale (a renewal
//!   changes its bytes), and creates its own, again only if none exists. Two takers never
//!   both win: only one create succeeds, and no taker removes a fresh lock.
//! - It is confirmed (still ours, not stale, renewed) before every switch of a view.
//!
//! Clients of the share must not cache these files: with Samba, `veto oplock files =
//! /.smriti-share-*/`. A leased copy of the lock file on a client hides renewals written
//! elsewhere.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use smriti_engine::HostClock;

use crate::error::LockError;
use crate::lock_file::{
    self, Holder, LockHolder, create_exclusive, lock_text, parse_lock, read_lock, rewrite,
    share_age, share_now,
};

/// The lock file's name in the shared folder.
pub const LOCK_FILE: &str = ".smriti-share-lock";
/// The takeover guard's name: held, by a no-replace create, while a stale lock is replaced.
pub const GUARD_FILE: &str = ".smriti-share-lock.takeover";
/// Attempts to take a lock that changes hands while it is being taken.
const ATTEMPTS: u32 = 8;

/// Who takes the lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockOwner {
    /// The host's name: one plain word, at most 128 bytes.
    pub host: String,
    /// This run's id, new each run: one plain word, at most 128 bytes.
    pub run: String,
}

/// How often the lock is renewed, and after how long without renewal it is stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LockTiming {
    /// The renewal period. Default 10 s.
    pub renew_every: Duration,
    /// A lock not renewed for this long, by the share's clock, is taken over. Default 60 s.
    pub stale_after: Duration,
}

impl Default for LockTiming {
    fn default() -> Self {
        LockTiming {
            renew_every: Duration::from_secs(10),
            stale_after: Duration::from_secs(60),
        }
    }
}

/// What taking the lock gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LockOutcome {
    /// The lock is ours: created, or ours already.
    Held,
    /// A stale lock was taken over; it is ours now.
    TakenOverStale {
        /// What the stale lock said.
        previous: Holder,
    },
    /// Another holder has it and renewed it within `stale_after`.
    HeldByOther {
        /// Its host; none when its file cannot be read (being written, or torn).
        host: Option<String>,
        /// How long ago it was last written, by the share's clock.
        age: Duration,
    },
}

/// A lock on one shared folder.
pub struct ShareLock {
    folder: PathBuf,
    owner: LockOwner,
    timing: LockTiming,
    clock: Box<dyn HostClock + Send>,
    renewed: u64,
    held: bool,
    last_renew_ms: u64,
}

/// What one attempt to take the lock found.
enum Attempt {
    Done(LockOutcome),
    Again,
}

impl ShareLock {
    /// A lock on `folder` for `owner`; nothing is taken yet. `clock` gives the local moment
    /// written for people and the renewal period; staleness never reads it.
    ///
    /// # Errors
    /// [`LockError::BadOwner`] for a host or run that is empty, long, or not one plain word.
    pub fn new(
        folder: &Path,
        owner: LockOwner,
        timing: LockTiming,
        clock: Box<dyn HostClock + Send>,
    ) -> Result<ShareLock, LockError> {
        if !lock_file::name_fits(&owner.host) || !lock_file::name_fits(&owner.run) {
            return Err(LockError::BadOwner);
        }
        Ok(ShareLock {
            folder: folder.to_path_buf(),
            owner,
            timing,
            clock,
            renewed: 0,
            held: false,
            last_renew_ms: 0,
        })
    }

    /// The shared folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// True while this lock believes it holds the folder (confirm before acting on it).
    pub fn is_held(&self) -> bool {
        self.held
    }

    fn path(&self) -> PathBuf {
        self.folder.join(LOCK_FILE)
    }

    fn text(&self) -> String {
        lock_text(&LockHolder {
            host: self.owner.host.clone(),
            run: self.owner.run.clone(),
            renewed: self.renewed,
            written_ms: self.clock.now_ms(),
        })
    }

    /// Takes the lock: creates it, finds it ours, or takes it over when stale.
    ///
    /// # Errors
    /// [`LockError::Io`] when the share fails; [`LockError::Contended`] when the lock changed
    /// hands on every attempt.
    pub fn acquire(&mut self) -> Result<LockOutcome, LockError> {
        for _attempt in 0..ATTEMPTS {
            if let Attempt::Done(outcome) = self.attempt()? {
                return Ok(outcome);
            }
        }
        Err(LockError::Contended)
    }

    /// One attempt to take the lock.
    fn attempt(&mut self) -> Result<Attempt, LockError> {
        self.renewed = 0;
        if create_exclusive(&self.path(), &self.text())? {
            self.mark_held();
            return Ok(Attempt::Done(LockOutcome::Held));
        }
        let Some((bytes, written)) = read_lock(&self.path())? else {
            return Ok(Attempt::Again);
        };
        let holder = parse_lock(&bytes);
        if holder.is(&self.owner.host, &self.owner.run) {
            self.adopt(&holder);
            self.renew()?;
            return Ok(Attempt::Done(LockOutcome::Held));
        }
        let age = share_age(share_now(&self.folder, &self.owner.run)?, written);
        if age < self.timing.stale_after {
            let host = holder.host();
            return Ok(Attempt::Done(LockOutcome::HeldByOther { host, age }));
        }
        self.take_over(&bytes, holder)
    }

    /// Takes over a lock judged stale, whose bytes were `judged`, under the takeover guard:
    /// only the guard's holder removes a lock, and only the very lock it judged (a renewal
    /// changes the bytes), so a fresh lock is never removed by a taker.
    fn take_over(&mut self, judged: &[u8], previous: Holder) -> Result<Attempt, LockError> {
        let guard = self.folder.join(GUARD_FILE);
        if !create_exclusive(&guard, &self.text())? {
            self.clear_stale_guard(&guard)?;
            return Ok(Attempt::Again);
        }
        let taken = self.replace_judged(judged);
        fs::remove_file(&guard).map_err(LockError::io("remove takeover guard"))?;
        if !taken? {
            return Ok(Attempt::Again);
        }
        self.mark_held();
        Ok(Attempt::Done(LockOutcome::TakenOverStale { previous }))
    }

    /// Under the guard: removes the lock if it still holds the `judged` bytes, then creates
    /// ours only if none exists; true when ours was created.
    fn replace_judged(&mut self, judged: &[u8]) -> Result<bool, LockError> {
        let now = read_lock(&self.path())?.map(|(bytes, _written)| bytes);
        match now {
            Some(bytes) if bytes == judged => match fs::remove_file(self.path()) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(LockError::io("remove stale lock")(error)),
            },
            Some(_renewed_or_new) => return Ok(false),
            None => {}
        }
        create_exclusive(&self.path(), &self.text())
    }

    /// Removes a takeover guard left by a taker that stopped (a crash), once it is stale by
    /// the share's clock. It is moved aside and read again first; a guard that is not the one
    /// judged is put back.
    fn clear_stale_guard(&self, guard: &Path) -> Result<(), LockError> {
        let Some((judged, written)) = read_lock(guard)? else {
            return Ok(());
        };
        let age = share_age(share_now(&self.folder, &self.owner.run)?, written);
        if age < self.timing.stale_after {
            return Ok(());
        }
        let aside = self
            .folder
            .join(format!("{GUARD_FILE}.cleared-{}", self.owner.run));
        match fs::rename(guard, &aside) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(LockError::io("move stale guard aside")(error)),
        }
        let moved = read_lock(&aside)?.map(|(bytes, _written)| bytes);
        if let Some(bytes) = moved.filter(|bytes| *bytes != judged) {
            let _restored = create_exclusive(guard, &String::from_utf8_lossy(&bytes))?;
        }
        fs::remove_file(&aside).map_err(LockError::io("remove stale guard"))
    }

    fn mark_held(&mut self) {
        self.held = true;
        self.last_renew_ms = self.clock.now_ms();
    }

    /// Takes the renewal count of our own lock found on the share (a run that restarted).
    fn adopt(&mut self, holder: &Holder) {
        if let Holder::Known(found) = holder {
            self.renewed = found.renewed;
        }
        self.held = true;
    }

    /// Renews the lock now.
    ///
    /// # Errors
    /// [`LockError::NotHeld`] when it was never taken; [`LockError::Lost`] when the file is
    /// gone or names another holder (this lock no longer holds); [`LockError::Io`].
    pub fn renew(&mut self) -> Result<(), LockError> {
        let _written = self.ours()?;
        self.renewed = self.renewed.saturating_add(1);
        if !rewrite(&self.path(), &self.text())? {
            return Err(self.lost(None));
        }
        self.last_renew_ms = self.clock.now_ms();
        Ok(())
    }

    /// Renews the lock when its period has passed on the local clock (or the clock went
    /// back); true when it renewed.
    ///
    /// # Errors
    /// As [`ShareLock::renew`].
    pub fn renew_if_due(&mut self) -> Result<bool, LockError> {
        let now = self.clock.now_ms();
        let period = u64::try_from(self.timing.renew_every.as_millis()).unwrap_or(u64::MAX);
        let due = now < self.last_renew_ms || now.saturating_sub(self.last_renew_ms) >= period;
        if due {
            self.renew()?;
        }
        Ok(due)
    }

    /// Confirms, before a switch, that the lock is ours and not stale by the share's clock,
    /// and renews it.
    ///
    /// # Errors
    /// [`LockError::Lost`] when another holder has it; [`LockError::Stale`] when it went
    /// unrenewed for `stale_after` (another engine may take it at any moment); as
    /// [`ShareLock::renew`].
    pub fn confirm(&mut self) -> Result<(), LockError> {
        let written = self.ours()?;
        let age = share_age(share_now(&self.folder, &self.owner.run)?, written);
        if age >= self.timing.stale_after {
            return Err(LockError::Stale { age });
        }
        self.renew()
    }

    /// Releases the lock if it is still ours.
    ///
    /// # Errors
    /// [`LockError::Io`] when the file cannot be removed; as [`ShareLock::confirm`] when it
    /// is not ours.
    pub fn release(&mut self) -> Result<(), LockError> {
        let _written = self.ours()?;
        self.held = false;
        match fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(LockError::io("remove lock")(error)),
        }
    }

    /// Checks that the lock file is ours; its modification time.
    fn ours(&mut self) -> Result<std::time::SystemTime, LockError> {
        if !self.held {
            return Err(LockError::NotHeld);
        }
        let Some((bytes, written)) = read_lock(&self.path())? else {
            return Err(self.lost(None));
        };
        let holder = parse_lock(&bytes);
        if !holder.is(&self.owner.host, &self.owner.run) {
            return Err(self.lost(Some(holder)));
        }
        Ok(written)
    }

    fn lost(&mut self, now: Option<Holder>) -> LockError {
        self.held = false;
        LockError::Lost { now }
    }
}
