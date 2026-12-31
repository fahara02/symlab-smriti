//! Copies at one folder place, each wish of the core carried out with the place and the native
//! layout: publish (the whole create-only recipe, then the manifest), hash, set aside, hold,
//! remove, and the sweep of temporary files.

use std::io::{self, Read};
use std::time::Duration;

use smriti_core::{DurationMs, ObjectId, WishAnswer, WishFailure, WishId};
use smriti_layout::native::{self, manifest::ObjectManifest};
use smriti_store::{FolderPlace, Key, Place, PlaceError, sha256_of, to_hex};

use crate::ids::{core_object, layout_object};

/// Bytes read at a time while hashing a copy.
const HASH_BUFFER_BYTES: u32 = 65_536;
/// How long a removal decided by the engine itself may take: moving a damaged copy aside, and
/// the object's small files after its bytes.
const OWN_REMOVAL_MS: u64 = 60_000;
/// The folder damaged copies are kept in.
const ASIDE_FOLDER: &str = "aside";

/// The core's failure for a place's error.
pub fn failure_of(error: &PlaceError) -> WishFailure {
    match error {
        PlaceError::FsyncFailed { .. } => WishFailure::FlushFailed,
        PlaceError::Refused(_) => WishFailure::Refused,
        PlaceError::NotAPlace | PlaceError::Remote(_) => WishFailure::Unreachable,
        PlaceError::Io { error, .. } if error.kind() == io::ErrorKind::StorageFull => {
            WishFailure::Full
        }
        PlaceError::Io { .. }
        | PlaceError::InvalidKey(_)
        | PlaceError::NotFound(_)
        | PlaceError::Exists { .. }
        | PlaceError::ReadBackMismatch(_)
        | PlaceError::CloneRefused { .. }
        | PlaceError::DirectoryTooLarge { .. }
        | PlaceError::Crashed { .. }
        | PlaceError::Sealing(_)
        | PlaceError::Internal(_) => WishFailure::Io,
        _ => WishFailure::Io,
    }
}

/// The key of an object's bytes.
fn content(object: ObjectId) -> Option<Key> {
    native::content_key(&layout_object(object)).ok()
}

/// The answer when a key cannot be made: a bug, reported to the core as an error of the place.
const NO_KEY: WishAnswer = WishAnswer::Failed(WishFailure::Io);

/// Creates the object's bytes from `source` by the place's whole recipe (temporary file,
/// flush, no-replace rename, folder flush, read back), then its manifest and sidecar when the
/// bytes are the object's. An existing file is never replaced: the same bytes are already
/// there, other bytes a mismatch. At a sealed place, `sealed` gets the new copy's ciphertext
/// digest.
pub fn publish(
    place: &dyn Place,
    manifest: &ObjectManifest,
    source: &mut dyn Read,
    sealed: &mut Option<[u8; 32]>,
) -> WishAnswer {
    let Some(key) = content(core_object(manifest.id)) else {
        return NO_KEY;
    };
    let answer = match place.put_new(&key, source) {
        Ok(receipt) if receipt.sha256 != manifest.id.0 => return WishAnswer::Published,
        Ok(receipt) => {
            *sealed = receipt.sealed_sha256;
            WishAnswer::Published
        }
        Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => WishAnswer::AlreadyThere,
        Err(PlaceError::Exists {
            same_bytes: false, ..
        }) => return WishAnswer::Mismatch,
        Err(error) => return WishAnswer::Failed(failure_of(&error)),
    };
    // A manifest with other facts already there stays; the bytes are the object's either way.
    match native::put_manifest(place, manifest) {
        Ok(_) | Err(smriti_layout::LayoutError::Mismatch(_)) => answer,
        Err(_other) => WishAnswer::Failed(WishFailure::Io),
    }
}

/// True when the object's bytes have a name at the place (its folder entry was flushed by the
/// recipe before `publish` answered).
pub fn named(place: &dyn Place, object: ObjectId) -> WishAnswer {
    let Some(key) = content(object) else {
        return NO_KEY;
    };
    match place.head(&key) {
        Ok(_head) => WishAnswer::Done,
        Err(error) => WishAnswer::Failed(failure_of(&error)),
    }
}

/// Reads the copy whole and hashes it.
pub fn hash(place: &dyn Place, object: ObjectId) -> WishAnswer {
    let Some(key) = content(object) else {
        return NO_KEY;
    };
    let mut reader = match place.get(&key) {
        Ok(reader) => reader,
        Err(PlaceError::NotFound(_)) => return WishAnswer::NotFound,
        Err(error) => return WishAnswer::Failed(failure_of(&error)),
    };
    match sha256_of(&mut reader, HASH_BUFFER_BYTES) {
        Ok((_size, digest)) => WishAnswer::Hashed(ObjectId(digest)),
        Err(_error) => WishAnswer::Failed(WishFailure::Io),
    }
}

/// Moves a damaged copy aside, keeping it: its bytes are copied to `aside/<object>/<wish>`,
/// then removed from the object's folder, so the place may be written again.
pub fn set_aside(place: &dyn Place, object: ObjectId, wish: WishId) -> WishAnswer {
    let Some(key) = content(object) else {
        return NO_KEY;
    };
    let mut reader = match place.get(&key) {
        Ok(reader) => reader,
        Err(PlaceError::NotFound(_)) => return WishAnswer::Done,
        Err(error) => return WishAnswer::Failed(failure_of(&error)),
    };
    let name = format!(
        "{ASIDE_FOLDER}/{}/{:010}-{:016}",
        to_hex(&object.0),
        wish.epoch.0,
        wish.number
    );
    let Ok(aside) = Key::new(&name) else {
        return WishAnswer::Failed(WishFailure::Io);
    };
    match place.put_new(&aside, &mut reader) {
        Ok(_)
        | Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => {}
        Err(error) => return WishAnswer::Failed(failure_of(&error)),
    }
    let before = place.now().plus(Duration::from_millis(OWN_REMOVAL_MS));
    match place.remove(&key, before) {
        Ok(_removed) => WishAnswer::Done,
        Err(error) => WishAnswer::Failed(failure_of(&error)),
    }
}

/// Asks the place to hold the copy for `duration` on its own clock.
pub fn hold(place: &dyn Place, object: ObjectId, duration: DurationMs, boot: u64) -> WishAnswer {
    let Some(key) = content(object) else {
        return NO_KEY;
    };
    match place.hold(&key, Duration::from_millis(duration.0)) {
        Ok(_ticket) => WishAnswer::Held {
            duration,
            holder_boot: boot,
        },
        Err(PlaceError::NotFound(_)) => WishAnswer::NotFound,
        Err(error) => WishAnswer::Failed(failure_of(&error)),
    }
}

/// Removes the copy if the place's clock is still within `remaining` and no hold stands on it,
/// then the object's small files. `None`: the last moment has passed, refused.
pub fn remove(place: &dyn Place, object: ObjectId, remaining: Option<Duration>) -> WishAnswer {
    let Some(remaining) = remaining else {
        return WishAnswer::Failed(WishFailure::Refused);
    };
    let before = place.now().plus(remaining);
    let Ok([bytes, declaration, manifest, sidecar]) = native::object_keys(&layout_object(object))
    else {
        return WishAnswer::Failed(WishFailure::Io);
    };
    if let Err(error) = place.remove(&bytes, before) {
        return WishAnswer::Failed(failure_of(&error));
    }
    let later = place.now().plus(Duration::from_millis(OWN_REMOVAL_MS));
    for key in [sidecar, manifest, declaration] {
        // Left-over small files describe an object no longer there; a later removal finishes.
        let _removed = place.remove(&key, later);
    }
    WishAnswer::Removed
}

/// Removes temporary files of earlier runs; no receipt ever names one. `None`: the place is not
/// at hand.
pub fn clean(place: Option<&FolderPlace>) -> WishAnswer {
    let Some(place) = place else {
        return WishAnswer::Failed(WishFailure::Unreachable);
    };
    match place.sweep_temporary_files() {
        Ok(_count) => WishAnswer::Done,
        Err(error) => WishAnswer::Failed(failure_of(&error)),
    }
}
