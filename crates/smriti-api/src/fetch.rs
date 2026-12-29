//! Fetching one object back to a destination: a new file, never over an existing one, every
//! byte hashed on the way, from a verified copy at an attached place.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use smriti_core::{CopyState, ObjectId, PlaceId};
use smriti_engine::Engine;
use smriti_layout::native;
use smriti_store::{Place, copy_hashing, sha256_of};

/// Bytes read at a time.
const BUFFER_BYTES: u32 = 65_536;
/// Tries of an item that fails.
pub const ATTEMPTS_MAX: u32 = 3;

/// How one item ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fetched {
    /// Written; this many bytes.
    Sent(u64),
    /// Refused, final at once; the reason code.
    Refused(&'static str),
    /// Failed this try; the reason code.
    Failed(&'static str),
}

/// True for an absolute path without `..`.
pub fn path_is_valid(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|part| part == Component::ParentDir)
}

/// True when `path` lies under one of `roots`.
pub fn under_roots(path: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|root| path.starts_with(root))
}

/// Fetches `object` to `destination` from the first verified copy at one of the `attached`
/// places that reads whole. The places whose copy could not be read, or did not hash to the
/// object, come back too, so the caller can have those copies checked by the archive.
pub fn fetch_one(
    engine: &Engine,
    attached: &[PlaceId],
    object: ObjectId,
    destination: &Path,
) -> (Fetched, Vec<PlaceId>) {
    let record = match engine.record(object) {
        Ok(Some(record)) => record,
        Ok(None) => return (Fetched::Refused("unknown_object"), Vec::new()),
        Err(_) => return (Fetched::Failed("io"), Vec::new()),
    };
    if record.withdrawn {
        return (Fetched::Refused("withdrawn"), Vec::new());
    }
    if destination.symlink_metadata().is_ok() {
        let answer = match same_bytes(destination, object) {
            Ok(true) => Fetched::Sent(record.size.0),
            Ok(false) | Err(_) => Fetched::Refused("destination_exists"),
        };
        return (answer, Vec::new());
    }
    let mut sources: Vec<PlaceId> = record
        .copies
        .iter()
        .filter(|copy| matches!(copy.state, CopyState::Verified { .. }))
        .map(|copy| copy.place)
        .filter(|place| attached.contains(place))
        .collect();
    sources.sort();
    let mut outcome = Fetched::Failed("no_reachable_copy");
    let mut doubted_places = Vec::new();
    for place in sources {
        let Some(copies) = engine.copies(place) else {
            continue;
        };
        let (fetched, doubted) = copy_from(copies, object, destination);
        outcome = fetched;
        if doubted {
            doubted_places.push(place);
        }
        if matches!(outcome, Fetched::Sent(_)) {
            break;
        }
    }
    (outcome, doubted_places)
}

/// True when the file at `path` hashes to `object`.
fn same_bytes(path: &Path, object: ObjectId) -> io::Result<bool> {
    let mut file = File::open(path)?;
    Ok(sha256_of(&mut file, BUFFER_BYTES)?.1 == object.0)
}

/// Copies from one place through a temporary file beside the destination, then links it in
/// under the destination's name, which fails if a file came there meanwhile.
/// True beside the outcome when the copy itself is in doubt: it could not be read (missing or
/// unreadable), or its bytes did not hash to the object. An error writing the destination is
/// not the copy's.
fn copy_from(place: &dyn Place, object: ObjectId, destination: &Path) -> (Fetched, bool) {
    let Ok(key) = native::content_key(&smriti_layout::ObjectId(object.0)) else {
        return (Fetched::Failed("io"), false);
    };
    let Ok(mut reader) = place.get(&key) else {
        return (Fetched::Failed("io"), true);
    };
    let mut temporary = destination.as_os_str().to_owned();
    temporary.push(".smriti-part");
    let temporary = PathBuf::from(temporary);
    let outcome = write_checked(&mut reader, object, &temporary).and_then(|sent| match sent {
        Some(bytes) => publish(&temporary, destination).map(|()| Some(bytes)),
        None => Ok(None),
    });
    let _cleaned = fs::remove_file(&temporary);
    match outcome {
        Ok(Some(bytes)) => (Fetched::Sent(bytes), false),
        Ok(None) => (Fetched::Failed("digest_mismatch"), true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            (Fetched::Refused("destination_exists"), false)
        }
        Err(_) => (Fetched::Failed("io"), false),
    }
}

/// Writes the bytes to a new temporary file and flushes it; none when they do not hash to
/// the object.
fn write_checked(
    reader: &mut dyn io::Read,
    object: ObjectId,
    temporary: &Path,
) -> io::Result<Option<u64>> {
    if let Some(parent) = temporary.parent() {
        fs::create_dir_all(parent)?;
    }
    let _stale = fs::remove_file(temporary);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temporary)?;
    let (size, digest) = copy_hashing(reader, &mut file, BUFFER_BYTES)?;
    if digest != object.0 {
        return Ok(None);
    }
    file.sync_all()?;
    Ok(Some(size))
}

/// Gives the checked file the destination's name without replacing anything there.
fn publish(temporary: &Path, destination: &Path) -> io::Result<()> {
    match fs::hard_link(temporary, destination) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
        Err(_) if destination.symlink_metadata().is_err() => fs::rename(temporary, destination),
        Err(error) => Err(error),
    }
}
