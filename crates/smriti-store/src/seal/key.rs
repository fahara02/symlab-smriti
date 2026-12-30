//! The key of a sealed place: read from a file the host gives, which must not lie inside the
//! place it opens. Its id (a hash of the key, never the key) is written in every sealed file so
//! a wrong key is told apart from damage.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::error::{PlaceError, SealFault};
use crate::ids::to_hex;

/// The first line of a key file.
pub const KEY_FILE_HEADER: &str = "smriti-seal-key 1";
/// The longest key file read.
const KEY_FILE_BYTES_MAX: u64 = 1_024;

/// Where the sealed place lies, for the check that its key lies elsewhere.
#[derive(Clone, Copy, Debug)]
pub enum PlaceLocation<'a> {
    /// A folder place at this root: the key file must not be inside it.
    Folder(&'a Path),
    /// A remote store: a local key file is never on it.
    Remote,
}

/// A 256-bit key and its id: a place's seal key (format 1, read only now) or a tenant's
/// key-encryption key. The key is never printed, and is wiped from memory when dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct SealKey {
    bytes: [u8; 32],
    id: [u8; 8],
}

impl Drop for SealKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl std::fmt::Debug for SealKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "SealKey(id {}, key hidden)", to_hex(&self.id))
    }
}

impl SealKey {
    /// A key from its 32 bytes.
    pub fn from_bytes(bytes: [u8; 32]) -> SealKey {
        let mut hasher = Sha256::new();
        hasher.update(b"smriti-seal-key-id\n");
        hasher.update(bytes);
        let digest = hasher.finalize();
        let mut id = [0_u8; 8];
        for (slot, byte) in id.iter_mut().zip(digest.iter()) {
            *slot = *byte;
        }
        SealKey { bytes, id }
    }

    /// A new key from the system's random source.
    pub fn random() -> Result<SealKey, PlaceError> {
        let mut bytes = [0_u8; 32];
        getrandom::fill(&mut bytes).map_err(|_error| seal(SealFault::NoRandomness))?;
        let key = SealKey::from_bytes(bytes);
        bytes.zeroize();
        Ok(key)
    }

    /// Reads the key file at `path`, refusing one that lies inside the place.
    pub fn load(path: &Path, place: PlaceLocation<'_>) -> Result<SealKey, PlaceError> {
        check_apart(path, place)?;
        let file = fs::File::open(path).map_err(|_error| seal(SealFault::KeyUnreadable))?;
        let mut text = String::new();
        let _count = file
            .take(KEY_FILE_BYTES_MAX)
            .read_to_string(&mut text)
            .map_err(|_error| seal(SealFault::KeyUnreadable))?;
        let text = zeroize::Zeroizing::new(text);
        parse_key_text(&text).map(SealKey::from_bytes)
    }

    /// The key's bytes.
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.bytes
    }

    /// The key's id, as written in sealed files.
    pub fn id(&self) -> [u8; 8] {
        self.id
    }
}

/// Writes a new random key to `path`, create-only and synced, outside any place.
pub fn write_new_key_file(path: &Path) -> Result<(), PlaceError> {
    write_key_file(path, &SealKey::random()?)
}

/// Writes `key` to a new key file at `path`, create-only and synced; on unix only its owner
/// may read or write it (mode 0600).
pub fn write_key_file(path: &Path, key: &SealKey) -> Result<(), PlaceError> {
    let mut options = OpenOptions::new();
    let _options = options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _options = options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(PlaceError::io("create key file"))?;
    let text = zeroize::Zeroizing::new(format!("{KEY_FILE_HEADER}\n{}\n", to_hex(key.bytes())));
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(PlaceError::io("write key file"))
}

fn seal(fault: SealFault) -> PlaceError {
    PlaceError::Sealing(fault)
}

/// Refuses a key file that is the place's root or lies under it, links resolved.
fn check_apart(path: &Path, place: PlaceLocation<'_>) -> Result<(), PlaceError> {
    check_apart_of(
        path,
        place,
        SealFault::KeyUnreadable,
        SealFault::KeyOnSamePlace,
    )
}

/// Refuses a file that is the place's root or lies under it, links resolved: `unreadable` when
/// it cannot be resolved, `same_place` when it lies inside.
pub(crate) fn check_apart_of(
    path: &Path,
    place: PlaceLocation<'_>,
    unreadable: SealFault,
    same_place: SealFault,
) -> Result<(), PlaceError> {
    let PlaceLocation::Folder(root) = place else {
        return Ok(());
    };
    let file = fs::canonicalize(path).map_err(|_error| seal(unreadable))?;
    let root = fs::canonicalize(root).map_err(PlaceError::io("resolve place root"))?;
    if file.starts_with(&root) {
        return Err(seal(same_place));
    }
    Ok(())
}

fn parse_key_text(text: &str) -> Result<[u8; 32], PlaceError> {
    let mut lines = text.lines();
    if lines.next() != Some(KEY_FILE_HEADER) {
        return Err(seal(SealFault::KeyMalformed));
    }
    let digits = lines.next().unwrap_or("").trim().as_bytes();
    if digits.len() != 64 {
        return Err(seal(SealFault::KeyMalformed));
    }
    let mut bytes = [0_u8; 32];
    for (slot, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).map_err(|_bad| seal(SealFault::KeyMalformed))?;
        *slot = u8::from_str_radix(pair, 16).map_err(|_bad| seal(SealFault::KeyMalformed))?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-SEAL-003
    #[test]
    fn key_text_is_read_strictly() {
        let good = format!("{KEY_FILE_HEADER}\n{}\n", "ab".repeat(32));
        assert_eq!(parse_key_text(&good).unwrap(), [0xab; 32]);
        assert!(parse_key_text("smriti-seal-key 2\n00\n").is_err());
        let short = format!("{KEY_FILE_HEADER}\n{}\n", "ab".repeat(31));
        assert!(parse_key_text(&short).is_err());
        let bad = format!("{KEY_FILE_HEADER}\n{}\n", "zz".repeat(32));
        assert!(parse_key_text(&bad).is_err());
    }

    #[test]
    fn the_id_is_not_the_key() {
        let key = SealKey::from_bytes([1; 32]);
        assert_ne!(&key.id()[..], &[1_u8; 8][..]);
        assert!(!format!("{key:?}").contains("0101010101"));
    }
}
