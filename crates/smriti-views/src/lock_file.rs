//! The lock file's text and the share's own clock. The file names its holder (host and run),
//! how many times it was renewed, and the holder's local moment, for people only. Whether a
//! lock is stale is never judged by any host's clock: a probe file is written on the same share
//! and the lock's modification time is compared with the probe's, both set by the share.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::error::LockError;

/// The first line of every lock file; the number is the format's version.
pub const LOCK_HEADER: &str = "smriti-share-lock 1";
/// The longest host or run name, in bytes.
pub const OWNER_NAME_BYTES_MAX: usize = 128;
/// The longest lock file read, in bytes.
const LOCK_BYTES_MAX: u64 = 4_096;

/// Who holds a lock, as its file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockHolder {
    /// The host's name.
    pub host: String,
    /// The run's id.
    pub run: String,
    /// How many times it was renewed.
    pub renewed: u64,
    /// The holder's local moment at the last write, in milliseconds: for people only.
    pub written_ms: u64,
}

/// What a lock file says of its holder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    /// A readable lock file.
    Known(LockHolder),
    /// A lock file that cannot be read: being written, or torn by a power cut.
    Unreadable,
}

impl Holder {
    /// The holder's host, if the file could be read.
    pub fn host(&self) -> Option<String> {
        match self {
            Holder::Known(holder) => Some(holder.host.clone()),
            Holder::Unreadable => None,
        }
    }

    /// True when the file names this host and run.
    pub fn is(&self, host: &str, run: &str) -> bool {
        matches!(self, Holder::Known(holder) if holder.host == host && holder.run == run)
    }
}

/// The canonical text of a lock file.
pub fn lock_text(holder: &LockHolder) -> String {
    format!(
        "{LOCK_HEADER}\nhost {}\nrun {}\nrenewed {}\nat {}\n",
        holder.host, holder.run, holder.renewed, holder.written_ms
    )
}

/// The holder a lock file's bytes name.
pub fn parse_lock(bytes: &[u8]) -> Holder {
    let parsed = std::str::from_utf8(bytes).ok().and_then(|text| {
        let mut lines = text.lines();
        let header = lines.next()?;
        let holder = LockHolder {
            host: lines.next()?.strip_prefix("host ")?.to_owned(),
            run: lines.next()?.strip_prefix("run ")?.to_owned(),
            renewed: lines.next()?.strip_prefix("renewed ")?.parse().ok()?,
            written_ms: lines.next()?.strip_prefix("at ")?.parse().ok()?,
        };
        (header == LOCK_HEADER && lock_text(&holder) == text).then_some(holder)
    });
    parsed.map_or(Holder::Unreadable, Holder::Known)
}

/// True when `name` can stand in a lock file: not empty, short, one plain line.
pub fn name_fits(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= OWNER_NAME_BYTES_MAX
        && !name
            .chars()
            .any(|character| character.is_control() || character == ' ')
}

/// Creates the lock file only if none exists (no-replace create), with `text`, flushed.
/// `Ok(false)` when a lock file exists already.
pub fn create_exclusive(path: &Path, text: &str) -> Result<bool, LockError> {
    let mut file = match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(LockError::io("create lock")(error)),
    };
    file.write_all(text.as_bytes())
        .map_err(LockError::io("write lock"))?;
    file.sync_all().map_err(LockError::io("flush lock"))?;
    Ok(true)
}

/// Writes `text` over the existing lock file (a renewal); `Ok(false)` when it is gone.
pub fn rewrite(path: &Path, text: &str) -> Result<bool, LockError> {
    let mut file = match OpenOptions::new().write(true).truncate(true).open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(LockError::io("open lock")(error)),
    };
    file.write_all(text.as_bytes())
        .map_err(LockError::io("renew lock"))?;
    file.sync_all().map_err(LockError::io("flush lock"))?;
    Ok(true)
}

/// The lock file's bytes and modification time; none when there is no lock file.
pub fn read_lock(path: &Path) -> Result<Option<(Vec<u8>, SystemTime)>, LockError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(LockError::io("open lock")(error)),
    };
    let modified = file
        .metadata()
        .and_then(|metadata| metadata.modified())
        .map_err(LockError::io("lock time"))?;
    let mut bytes = Vec::new();
    let _count = io::Read::read_to_end(&mut io::Read::take(file, LOCK_BYTES_MAX), &mut bytes)
        .map_err(LockError::io("read lock"))?;
    Ok(Some((bytes, modified)))
}

/// The share's present moment: the modification time of a probe file just written there.
pub fn share_now(folder: &Path, run: &str) -> Result<SystemTime, LockError> {
    let probe: PathBuf = folder.join(format!(".smriti-share-probe-{run}"));
    let mut file = File::create(&probe).map_err(LockError::io("create probe"))?;
    file.write_all(b"probe\n")
        .map_err(LockError::io("write probe"))?;
    file.sync_all().map_err(LockError::io("flush probe"))?;
    drop(file);
    let now = fs::metadata(&probe)
        .and_then(|metadata| metadata.modified())
        .map_err(LockError::io("probe time"));
    // The probe is only a clock reading; a probe left by a failed removal is written over.
    let _removed = fs::remove_file(&probe);
    now
}

/// How long ago, by the share's clock, the lock was last written; zero for a lock written
/// after the probe.
pub fn share_age(share_now: SystemTime, lock_written: SystemTime) -> Duration {
    share_now
        .duration_since(lock_written)
        .unwrap_or(Duration::ZERO)
}
