//! The native layout: object folders by OCFL storage extension 0004 (sha256, 3 tuples of 3),
//! each with its bytes, a small canonical manifest and a sidecar written last; declaration files
//! and a human-readable spec at the root.

pub mod listing;
pub mod manifest;
pub mod spec;

use std::io::Read;

use smriti_store::{Key, Place, PlaceError, sha256_bytes, sha256_of, to_hex};

use crate::error::LayoutError;
use crate::object_id::ObjectId;
use manifest::{MANIFEST_BYTES_MAX, ObjectManifest};

/// The file of an object's bytes, inside its folder.
pub const CONTENT_FILE: &str = "content";
/// The file of an object's manifest, inside its folder.
pub const MANIFEST_FILE: &str = "manifest.txt";
/// The sidecar of the manifest, written last: the object's commit point.
pub const SIDECAR_FILE: &str = "manifest.txt.sha256";
/// Hex digits per tuple and number of tuples, as in the extension's config.
const TUPLE_SIZE: usize = 3;
const TUPLE_COUNT: usize = 3;
/// Buffer for hashing small files read back from a place.
const SMALL_BUFFER_BYTES: u32 = 8_192;

/// What `put_object` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectReceipt {
    /// The object.
    pub id: ObjectId,
    /// Its folder, as a key prefix.
    pub folder: String,
    /// Whether the object was already complete at the place (a repeated write).
    pub already_there: bool,
}

/// Where an object stands at a place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectState {
    /// Complete: its sidecar matches its manifest.
    Committed(ObjectManifest),
    /// Its folder exists but has no sidecar yet: an unfinished write.
    Unfinished,
    /// Nothing at the place.
    Absent,
}

/// The folder of the object whose identifier is `identifier`, by extension 0004:
/// `aaa/bbb/ccc/<sha256 of identifier>`.
pub fn object_folder_for(identifier: &str) -> String {
    let digest = to_hex(&sha256_bytes(identifier.as_bytes()));
    let mut folder = String::new();
    for index in 0..TUPLE_COUNT {
        let start = index.saturating_mul(TUPLE_SIZE);
        let tuple = digest
            .get(start..start.saturating_add(TUPLE_SIZE))
            .unwrap_or_default();
        folder.push_str(tuple);
        folder.push('/');
    }
    folder.push_str(&digest);
    folder
}

/// The folder of object `id`: its identifier is the lowercase hex of the id.
pub fn object_folder(id: &ObjectId) -> String {
    object_folder_for(&id.to_hex())
}

/// Writes the declaration files and the spec, create-only. Safe to repeat.
pub fn init(place: &dyn Place) -> Result<(), LayoutError> {
    let declaration = format!("0={}", spec::STORE_DECLARATION);
    let config = format!("extensions/{}/config.json", spec::LAYOUT_EXTENSION);
    let store_value = format!("{}\n", spec::STORE_DECLARATION);
    let files: [(&str, &str); 4] = [
        (&declaration, &store_value),
        (spec::LAYOUT_FILE, spec::LAYOUT_JSON),
        (&config, spec::LAYOUT_CONFIG_JSON),
        (spec::SPEC_FILE, spec::SPEC_TEXT),
    ];
    for (name, text) in files {
        let _new = put_or_same(place, &key(name)?, text.as_bytes())?;
    }
    Ok(())
}

/// Lays out one object: bytes first, then the declaration and manifest, the sidecar last, so a
/// reader never finds a sidecar whose object is not durable. Safe to repeat.
pub fn put_object(
    place: &dyn Place,
    manifest: &ObjectManifest,
    source: &mut dyn Read,
) -> Result<ObjectReceipt, LayoutError> {
    let folder = object_folder(&manifest.id);
    put_content(place, &folder, manifest, source)?;
    let new = put_manifest(place, manifest)?;
    Ok(ObjectReceipt {
        id: manifest.id,
        folder,
        already_there: !new,
    })
}

/// Writes the declaration, the manifest and, last, the sidecar of an object whose bytes are
/// already durable at the place: the object's commit point. Safe to repeat; true when the
/// sidecar is new. A manifest with other facts is a mismatch, never replaced.
pub fn put_manifest(place: &dyn Place, manifest: &ObjectManifest) -> Result<bool, LayoutError> {
    let folder = object_folder(&manifest.id);
    let declaration = format!("{}\n", spec::OBJECT_DECLARATION);
    let declaration_key = key(&format!("{folder}/0={}", spec::OBJECT_DECLARATION))?;
    let _new = put_or_same(place, &declaration_key, declaration.as_bytes())?;
    let text = manifest.encode();
    let _new = put_or_same(
        place,
        &key(&format!("{folder}/{MANIFEST_FILE}"))?,
        text.as_bytes(),
    )?;
    let sidecar = sidecar_text(text.as_bytes());
    let sidecar_key = key(&format!("{folder}/{SIDECAR_FILE}"))?;
    put_or_same(place, &sidecar_key, sidecar.as_bytes())
}

/// The key of object `id`'s bytes.
pub fn content_key(id: &ObjectId) -> Result<Key, LayoutError> {
    key(&format!("{}/{CONTENT_FILE}", object_folder(id)))
}

/// Every key of object `id`'s folder: its bytes, declaration, manifest and sidecar.
pub fn object_keys(id: &ObjectId) -> Result<[Key; 4], LayoutError> {
    let folder = object_folder(id);
    Ok([
        key(&format!("{folder}/{CONTENT_FILE}"))?,
        key(&format!("{folder}/0={}", spec::OBJECT_DECLARATION))?,
        key(&format!("{folder}/{MANIFEST_FILE}"))?,
        key(&format!("{folder}/{SIDECAR_FILE}"))?,
    ])
}

/// Reads object `id`'s manifest and checks it against its sidecar.
pub fn read_object(place: &dyn Place, id: &ObjectId) -> Result<ObjectState, LayoutError> {
    let folder = object_folder(id);
    let sidecar_key = key(&format!("{folder}/{SIDECAR_FILE}"))?;
    let sidecar = match read_small(place, &sidecar_key) {
        Ok(bytes) => bytes,
        Err(LayoutError::Place(PlaceError::NotFound(_))) => {
            let content = key(&format!("{folder}/{CONTENT_FILE}"))?;
            let started = place.head(&content).is_ok();
            return Ok(if started {
                ObjectState::Unfinished
            } else {
                ObjectState::Absent
            });
        }
        Err(error) => return Err(error),
    };
    let manifest_key = key(&format!("{folder}/{MANIFEST_FILE}"))?;
    let text = read_small(place, &manifest_key)?;
    if sidecar_text(&text).as_bytes() != sidecar.as_slice() {
        return Err(LayoutError::SidecarMismatch(sidecar_key));
    }
    let text = String::from_utf8(text).map_err(|_bytes| manifest::ManifestProblem::Bytes)?;
    Ok(ObjectState::Committed(ObjectManifest::decode(&text)?))
}

/// The sidecar line for manifest bytes, as `sha256sum` writes it.
pub fn sidecar_text(manifest: &[u8]) -> String {
    format!("{}  {MANIFEST_FILE}\n", to_hex(&sha256_bytes(manifest)))
}

fn put_content(
    place: &dyn Place,
    folder: &str,
    manifest: &ObjectManifest,
    source: &mut dyn Read,
) -> Result<(), LayoutError> {
    let content_key = key(&format!("{folder}/{CONTENT_FILE}"))?;
    let receipt = match place.put_new(&content_key, source) {
        Ok(receipt) => receipt,
        Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => return Ok(()),
        Err(PlaceError::Exists {
            key,
            same_bytes: false,
        }) => {
            return Err(LayoutError::Mismatch(key));
        }
        Err(error) => return Err(error.into()),
    };
    let written = ObjectId(receipt.sha256);
    if written != manifest.id {
        return Err(LayoutError::IdentityMismatch {
            expected: manifest.id,
            written,
        });
    }
    if receipt.size != manifest.size {
        return Err(LayoutError::SizeMismatch {
            expected: manifest.size,
            written: receipt.size,
        });
    }
    Ok(())
}

/// Creates `key` with `bytes`; an existing file with the same bytes is fine (true if new).
fn put_or_same(place: &dyn Place, key: &Key, bytes: &[u8]) -> Result<bool, LayoutError> {
    let mut reader = bytes;
    match place.put_new(key, &mut reader) {
        Ok(_receipt) => Ok(true),
        Err(PlaceError::Exists {
            same_bytes: true, ..
        }) => Ok(false),
        Err(PlaceError::Exists {
            key,
            same_bytes: false,
        }) => Err(LayoutError::Mismatch(key)),
        Err(error) => Err(error.into()),
    }
}

/// Reads a small file whole, refusing one longer than a manifest may be.
fn read_small(place: &dyn Place, key: &Key) -> Result<Vec<u8>, LayoutError> {
    let reader = place.get(key)?;
    let mut bytes = Vec::new();
    let _count = reader
        .take(MANIFEST_BYTES_MAX.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(LayoutError::io("read small file"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MANIFEST_BYTES_MAX {
        return Err(manifest::ManifestProblem::Bytes.into());
    }
    Ok(bytes)
}

fn key(text: &str) -> Result<Key, LayoutError> {
    Key::new(text).map_err(|problem| LayoutError::Place(PlaceError::InvalidKey(problem)))
}

/// Hashes the bytes at `key`, for checks that read an object again.
pub fn hash_at(place: &dyn Place, key: &Key) -> Result<(u64, ObjectId), LayoutError> {
    let mut reader = place.get(key)?;
    let (size, digest) =
        sha256_of(&mut reader, SMALL_BUFFER_BYTES).map_err(LayoutError::io("hash"))?;
    Ok((size, ObjectId(digest)))
}
