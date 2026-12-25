//! The folder place: a folder on a local file system, with fsync, no-replace rename, folder
//! fsync and reflink. Its own bookkeeping lives in `.smriti/` at its root, a name no key can take.

mod clone;
mod list;
mod os;
mod probe;
mod put;

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::error::{PlaceError, Refusal};
use crate::fault::{FaultHook, NoFaults};
use crate::hold::HoldTable;
use crate::ids::{Mono, MonotonicClock, PlaceId, SystemClock};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Cloned, Head, HoldStatus, HoldTicket, ListEnd, Listed, Place, Receipt, Removed,
};

/// The folder of the place's own files, at its root.
pub const BOOKKEEPING_FOLDER: &str = ".smriti";
/// The file holding the place's UUID, inside the bookkeeping folder.
const ID_FILE: &str = "place-id";
/// The folder of temporary files, inside the bookkeeping folder.
const TEMP_FOLDER: &str = "tmp";
/// The first line of the id file.
const ID_FILE_HEADER: &str = "smriti-place 1";

/// Fsyncs the folder at `path` where the platform allows it, for the bookkeeping of places
/// built on a folder place.
pub(crate) fn sync_folder(path: &Path) -> std::io::Result<crate::place::DirectorySync> {
    os::sync_directory(path)
}

/// Bounds of one folder place, set when it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FolderLimits {
    /// Most entries one folder may hold before a listing refuses it: it bounds listing memory.
    /// Default 64,000 (the design's largest group).
    pub entries_per_folder_max: u32,
    /// Most holds at once. Default 4,096, the core's window.
    pub holds_max: u32,
    /// Bytes read or written at a time. Default 64 KiB.
    pub buffer_bytes: u32,
    /// Writes timed by a probe. Default 8.
    pub probe_fsync_samples: u32,
}

impl Default for FolderLimits {
    fn default() -> Self {
        FolderLimits {
            entries_per_folder_max: 64_000,
            holds_max: 4_096,
            buffer_bytes: 65_536,
            probe_fsync_samples: 8,
        }
    }
}

/// What a folder place is opened with: everything it touches beyond the folder is injected.
#[derive(Clone)]
pub struct FolderSetup {
    /// The monotonic clock holds are measured on.
    pub clock: Arc<dyn MonotonicClock>,
    /// Where writes are broken on purpose; [`NoFaults`] for real use.
    pub faults: Arc<dyn FaultHook>,
    /// This running instance's number: tickets of another instance answer "unknown". Give a
    /// new number at every start (a counter kept elsewhere, or random bits).
    pub instance: u64,
    /// The bounds.
    pub limits: FolderLimits,
}

impl FolderSetup {
    /// The system clock, no faults and default limits, for instance `instance`.
    pub fn new(instance: u64) -> FolderSetup {
        FolderSetup {
            clock: Arc::new(SystemClock::new()),
            faults: Arc::new(NoFaults),
            instance,
            limits: FolderLimits::default(),
        }
    }
}

/// A folder on a local file system, used as a place.
pub struct FolderPlace {
    root: PathBuf,
    id: PlaceId,
    setup: FolderSetup,
    holds: Mutex<HoldTable>,
    temp_counter: AtomicU64,
}

impl FolderPlace {
    /// Makes the existing folder `root` a place with the UUID `id`, written create-only and
    /// durably to `.smriti/place-id`. Refuses a folder that is already a place.
    pub fn create(root: &Path, id: PlaceId, setup: FolderSetup) -> Result<FolderPlace, PlaceError> {
        let bookkeeping = root.join(BOOKKEEPING_FOLDER);
        fs::create_dir(&bookkeeping).map_err(PlaceError::io("create bookkeeping folder"))?;
        fs::create_dir(bookkeeping.join(TEMP_FOLDER)).map_err(PlaceError::io("create temp"))?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(bookkeeping.join(ID_FILE))
            .map_err(PlaceError::io("create id file"))?;
        let text = format!("{ID_FILE_HEADER}\n{id}\n");
        file.write_all(text.as_bytes())
            .map_err(PlaceError::io("write id file"))?;
        file.sync_all().map_err(PlaceError::io("sync id file"))?;
        let _synced = os::sync_directory(&bookkeeping).map_err(PlaceError::io("sync folder"))?;
        let _synced = os::sync_directory(root).map_err(PlaceError::io("sync root"))?;
        Ok(FolderPlace::assemble(root, id, setup))
    }

    /// Opens the place at `root`, knowing it by the UUID written on it.
    pub fn open(root: &Path, setup: FolderSetup) -> Result<FolderPlace, PlaceError> {
        let path = root.join(BOOKKEEPING_FOLDER).join(ID_FILE);
        let mut text = String::new();
        let file = File::open(path).map_err(|_missing| PlaceError::NotAPlace)?;
        let _bytes = file
            .take(256)
            .read_to_string(&mut text)
            .map_err(|_unreadable| PlaceError::NotAPlace)?;
        let mut lines = text.lines();
        if lines.next() != Some(ID_FILE_HEADER) {
            return Err(PlaceError::NotAPlace);
        }
        let id = lines
            .next()
            .and_then(PlaceId::from_hex)
            .ok_or(PlaceError::NotAPlace)?;
        Ok(FolderPlace::assemble(root, id, setup))
    }

    /// The folder's path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Removes temporary files left by writes that never finished (a crash, a killed process).
    /// Always safe: a receipt names only final keys, never a temporary file. Returns how many
    /// were removed.
    pub fn sweep_temporary_files(&self) -> Result<u64, PlaceError> {
        let mut removed: u64 = 0;
        let entries = fs::read_dir(self.temp_folder()).map_err(PlaceError::io("read temp"))?;
        for entry in entries {
            let entry = entry.map_err(PlaceError::io("read temp entry"))?;
            fs::remove_file(entry.path()).map_err(PlaceError::io("remove temp"))?;
            removed = removed.saturating_add(1);
        }
        let _synced = os::sync_directory(&self.temp_folder()).map_err(PlaceError::io("sync"))?;
        Ok(removed)
    }

    fn assemble(root: &Path, id: PlaceId, setup: FolderSetup) -> FolderPlace {
        let holds = HoldTable::new(id, setup.instance, setup.limits.holds_max);
        FolderPlace {
            root: root.to_path_buf(),
            id,
            setup,
            holds: Mutex::new(holds),
            temp_counter: AtomicU64::new(0),
        }
    }

    fn temp_folder(&self) -> PathBuf {
        self.root.join(BOOKKEEPING_FOLDER).join(TEMP_FOLDER)
    }

    /// A fresh temporary path, unique within this instance.
    fn temp_path(&self) -> PathBuf {
        let number = self.temp_counter.fetch_add(1, Ordering::Relaxed);
        let name = format!("{:016x}-{number:016x}.tmp", self.setup.instance);
        self.temp_folder().join(name)
    }

    fn key_path(&self, key: &Key) -> PathBuf {
        let mut path = self.root.clone();
        path.extend(key.components());
        path
    }

    fn lock_holds(&self) -> Result<MutexGuard<'_, HoldTable>, PlaceError> {
        self.holds
            .lock()
            .map_err(|_poisoned| PlaceError::Internal("hold table lock poisoned"))
    }

    fn file_size(&self, key: &Key) -> Result<u64, PlaceError> {
        match fs::symlink_metadata(self.key_path(key)) {
            Ok(metadata) if metadata.is_file() => Ok(metadata.len()),
            Ok(_not_a_file) => Err(PlaceError::NotFound(key.clone())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(PlaceError::NotFound(key.clone()))
            }
            Err(error) => Err(PlaceError::Io {
                operation: "stat",
                error,
            }),
        }
    }
}

impl Place for FolderPlace {
    fn id(&self) -> PlaceId {
        self.id
    }

    fn now(&self) -> Mono {
        self.setup.clock.now()
    }

    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError> {
        put::put_new(self, key, source)
    }

    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError> {
        let _size = self.file_size(key)?;
        let file = File::open(self.key_path(key)).map_err(PlaceError::io("open"))?;
        Ok(Box::new(file))
    }

    fn head(&self, key: &Key) -> Result<Head, PlaceError> {
        Ok(Head {
            size: self.file_size(key)?,
        })
    }

    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError> {
        list::list(self, prefix, visit)
    }

    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError> {
        let _size = self.file_size(key)?;
        let now = self.now();
        self.lock_holds()?.grant(key, now, duration)
    }

    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError> {
        let now = self.now();
        self.lock_holds()?.status(ticket, now)
    }

    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError> {
        // The lock stays taken until the file is gone, so no hold is granted meanwhile.
        let mut holds = self.lock_holds()?;
        let now = self.now();
        if holds.held_for(key, now).is_some() {
            return Err(PlaceError::Refused(Refusal::Held));
        }
        if now >= before {
            return Err(PlaceError::Refused(Refusal::DeadlinePassed));
        }
        let path = self.key_path(key);
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Removed::AlreadyAbsent);
            }
            Err(error) => {
                return Err(PlaceError::Io {
                    operation: "remove",
                    error,
                });
            }
        }
        drop(holds);
        let folder = path.parent().unwrap_or(&self.root);
        let _synced = os::sync_directory(folder).map_err(PlaceError::io("sync folder"))?;
        Ok(Removed::Done)
    }

    fn clone_to(&self, key: &Key, destination: &Path) -> Result<Cloned, PlaceError> {
        clone::clone_to(self, key, destination)
    }

    fn probe(&self) -> Result<Capabilities, PlaceError> {
        probe::probe(self)
    }
}
