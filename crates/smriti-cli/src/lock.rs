//! The home lock: one program at a time per home folder. The lock file is made with
//! create-new, records `host=<name> pid=<number>`, and is removed when the command ends. A lock
//! left by a program that was killed is taken over when it names this host and a process that
//! is not running here; this can be known only where processes can be seen (Linux, through
//! `/proc`). Anywhere else, or when the file says less, the lock is removed by hand.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use crate::out::{self, CliError, ErrorClass};

/// The lock file's name in the home folder.
const LOCK_FILE: &str = "lock";

/// The home folder held by this program; let go when dropped.
#[derive(Debug)]
pub struct HomeLock {
    path: PathBuf,
}

impl HomeLock {
    /// Takes the home folder, takes over a lock left by a dead process of this host, or says
    /// which program holds it.
    pub fn take(home: &Path) -> Result<HomeLock, CliError> {
        fs::create_dir_all(home).map_err(|error| {
            let message = format!("cannot make home {}: {error}", home.display());
            CliError::of(ErrorClass::Storage, message)
        })?;
        let path = home.join(LOCK_FILE);
        let file = match create(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::AlreadyExists => take_over(&path)?,
            Err(error) => return Err(busy(&path, &error.to_string())),
        };
        write_owner(file);
        Ok(HomeLock { path })
    }
}

impl Drop for HomeLock {
    fn drop(&mut self) {
        let _removed = fs::remove_file(&self.path);
    }
}

/// Makes the lock file; fails when it is there.
fn create(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// Writes who holds the lock.
fn write_owner(mut file: File) {
    let host = host_name().unwrap_or_default();
    let _written = writeln!(file, "host={host} pid={}", std::process::id());
    let _synced = file.sync_all();
}

/// Takes over the lock at `path` when its owner is a process of this host that is not
/// running; otherwise says the home is in use.
fn take_over(path: &Path) -> Result<File, CliError> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let Some((host, pid)) = owner_of(&text) else {
        return Err(busy(path, "the lock does not say which process holds it"));
    };
    let here = host_name();
    if here.as_deref() != Some(host.as_str()) {
        return Err(busy(path, &format!("held by process {pid} on host {host}")));
    }
    if process_alive(pid) != Some(false) {
        return Err(busy(path, &format!("held by process {pid} on this host")));
    }
    fs::remove_file(path).map_err(|error| busy(path, &error.to_string()))?;
    let file = create(path).map_err(|error| busy(path, &error.to_string()))?;
    out::complain(&format!(
        "took over the lock left by process {pid} on this host, which is no longer running"
    ));
    Ok(file)
}

/// The "home in use" error, with the way out.
fn busy(path: &Path, why: &str) -> CliError {
    let shown = path.display();
    CliError::of(
        ErrorClass::Busy,
        format!("home is in use by another smriti program ({why}); if none runs, remove {shown}"),
    )
}

/// The host and pid a lock file names: `host=<name> pid=<number>`.
fn owner_of(text: &str) -> Option<(String, u32)> {
    let mut host = None;
    let mut pid = None;
    for word in text.split_whitespace() {
        if let Some(name) = word.strip_prefix("host=") {
            host = Some(name.to_owned()).filter(|name| !name.is_empty());
        } else if let Some(number) = word.strip_prefix("pid=") {
            pid = number.parse::<u32>().ok();
        }
    }
    Some((host?, pid?))
}

/// This host's name, where it can be read.
fn host_name() -> Option<String> {
    let name = fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("COMPUTERNAME").ok())?;
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

/// Whether process `pid` runs on this host: known on Linux only, none elsewhere.
fn process_alive(pid: u32) -> Option<bool> {
    if cfg!(target_os = "linux") {
        Some(Path::new("/proc").join(pid.to_string()).exists())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-CLI-013
    #[test]
    fn a_lock_names_its_host_and_process() {
        let owner = owner_of("host=north-box pid=4242\n");
        assert_eq!(owner, Some(("north-box".to_owned(), 4242)));
        assert_eq!(owner_of("4242\n"), None);
        assert_eq!(owner_of("host= pid=1"), None);
    }
}
