//! The one small interface every place implements, and the values it answers with.

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use crate::error::PlaceError;
use crate::ids::{Mono, PlaceId, Sha256Bytes};
use crate::key::{Key, Prefix};

/// Somewhere copies live. There is no overwrite in this interface: a file is created once, read
/// many times, and removed only before a deadline, never while held.
///
/// Every method is safe to call again after a failure: a create that failed is either absent
/// or present with the offered bytes, and the place says which.
pub trait Place {
    /// The UUID written on the place.
    fn id(&self) -> PlaceId;

    /// The present moment on the place's own monotonic clock, the clock its holds and removal
    /// deadlines are measured on.
    fn now(&self) -> Mono;

    /// Creates `key` with every byte of `source`, never replacing an existing file. Returns
    /// only when the file is durable by the place's recipe and its bytes were read back.
    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError>;

    /// Streams the bytes at `key`.
    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError>;

    /// The size of the file at `key`, without reading it.
    fn head(&self, key: &Key) -> Result<Head, PlaceError>;

    /// Calls `visit` for every key under `prefix`, in component-wise byte order, holding at most
    /// one folder's names per level in memory. `visit` may stop the walk.
    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError>;

    /// Promises not to remove `key` for `duration`, measured on this place's own monotonic
    /// clock. The promise lives as long as this instance: after a restart its tickets answer
    /// [`HoldStatus::Unknown`], never "ended".
    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError>;

    /// Where a hold stands now.
    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError>;

    /// Removes `key` if the place's clock is still before `before` and no hold on `key` is
    /// active; refuses otherwise. A missing key is reported, not an error.
    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError>;

    /// Makes `destination` share the extents of `key` (a reflink). Refuses with a typed reason
    /// when the file system cannot; never copies bytes instead.
    fn clone_to(&self, key: &Key, destination: &Path) -> Result<Cloned, PlaceError>;

    /// Measures what the place can do.
    fn probe(&self) -> Result<Capabilities, PlaceError>;
}

/// What `put_new` proves, step by step.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Receipt {
    /// The key created.
    pub key: Key,
    /// Bytes written.
    pub size: u64,
    /// SHA-256 of the bytes as they were written, equal to the bytes read back.
    pub sha256: Sha256Bytes,
    /// How the final name was made.
    pub created_by: CreatedBy,
    /// Whether the folder entry was made durable.
    pub directory_sync: DirectorySync,
    /// What the read-back could see.
    pub read_back: ReadBack,
    /// For a sealed place, the SHA-256 of the sealed bytes as the place stores them (the copy's
    /// ciphertext digest), `sha256` being the plain bytes'; none at a place that does not seal.
    pub sealed_sha256: Option<Sha256Bytes>,
}

/// How a file got its final name without replacing anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatedBy {
    /// `renameat2(RENAME_NOREPLACE)`.
    RenameNoReplace,
    /// `link()` (fails if the name exists), then the temporary name was removed.
    LinkThenUnlink,
    /// A conditional create on an object store (`If-None-Match: *`).
    ConditionalCreate,
}

/// Whether the folder that names the file was fsynced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectorySync {
    /// fsync on the folder returned success.
    Synced,
    /// The system offers no folder fsync this crate can call (Windows); the folder entry is
    /// left to the file system's own journal.
    NotOnThisPlatform,
    /// An object store has no folders: after its create answered, a `HEAD` confirmed the
    /// object is visible with the size written.
    StoreConfirmed,
}

/// What the read-back after writing could see. In every case it proves that the bytes now
/// reachable at the final name hash equal to the bytes offered, through the same path a later
/// reader takes. It never proves the medium: the first scheduled check does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadBack {
    /// The cached pages were advised away (`posix_fadvise(DONTNEED)`) after fsync and before
    /// reading. The advice is not binding, and a file system without a medium (tmpfs) keeps
    /// its pages, so the read may still have come from memory.
    AfterCacheDropAdvice,
    /// No cache advice was possible; the read most likely came from the page cache.
    PageCache,
    /// The bytes were read back from a remote store by a fresh `GET`.
    FromStore,
}

/// What `head` reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// Size in bytes.
    pub size: u64,
}

/// One entry of a listing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The key.
    pub key: Key,
    /// Its size in bytes.
    pub size: u64,
}

/// How a listing ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListEnd {
    /// Every key was visited.
    Complete {
        /// Keys visited.
        count: u64,
    },
    /// The visitor stopped the walk.
    Stopped {
        /// Keys visited, the last one included.
        count: u64,
    },
}

/// A hold granted by a place, measured on that place's clock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldTicket {
    /// The place that holds.
    pub place: PlaceId,
    /// The running instance of the place that granted it.
    pub instance: u64,
    /// The hold's number within that instance.
    pub number: u64,
    /// The key held.
    pub key: Key,
    /// When it was granted, on the holder's clock.
    pub granted: Mono,
    /// When it ends, on the holder's clock.
    pub ends: Mono,
}

/// Where a hold stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldStatus {
    /// The hold lasts for at least this long still, by the holder's clock.
    Active {
        /// Time left.
        remaining: Duration,
    },
    /// The hold has ended.
    Ended,
    /// The holder restarted (or the ticket is not its own): nobody knows. Never read this as
    /// "ended"; ask for a fresh hold.
    Unknown,
}

/// What `remove` did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removed {
    /// The file was removed and the folder fsynced where the platform allows.
    Done,
    /// There was no file at the key.
    AlreadyAbsent,
}

/// What a successful clone made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cloned {
    /// Size of the clone in bytes.
    pub size: u64,
}

/// Whether a place can do something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    /// It can, measured just now.
    Yes,
    /// It cannot, measured just now.
    No,
    /// The probe could not tell.
    Unknown,
}

/// What a probe measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Reflink (FICLONE) between two files of the place.
    pub reflink: Capability,
    /// `renameat2(RENAME_NOREPLACE)`; without it the place creates by link, then unlink.
    pub rename_no_replace: Capability,
    /// fsync of a folder.
    pub directory_sync: Capability,
    /// `posix_fadvise(DONTNEED)` before the read-back.
    pub cache_drop_advice: Capability,
    /// The cost of writing 4 KiB and fsyncing it, measured.
    pub fsync_cost: FsyncCost,
}

/// Measured fsync times of small writes, in nanoseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FsyncCost {
    /// How many writes were measured.
    pub samples: u32,
    /// The fastest.
    pub min_ns: u64,
    /// The middle one.
    pub median_ns: u64,
    /// The slowest.
    pub max_ns: u64,
}
