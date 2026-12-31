//! The key a drill record is signed with: an ed25519 seed read from a host-given file. The
//! public half is what anyone needs to verify a record offline.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use ed25519_dalek::{SigningKey, VerifyingKey};

/// The first line of a drill key file.
pub const DRILL_KEY_HEADER: &str = "smriti-drill-key 1";
/// The longest key file read.
const KEY_FILE_BYTES_MAX: u64 = 1_024;

/// Why a drill key could not be had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrillKeyError {
    /// The file could not be read.
    Unreadable,
    /// The file is not the header followed by 64 hexadecimal digits.
    Malformed,
    /// The file exists already (when writing a new one), or could not be written.
    NotWritten,
    /// The system gave no random bytes.
    NoRandomness,
}

/// The key that signs drill records. Never printed.
pub struct DrillKey {
    signing: SigningKey,
}

impl std::fmt::Debug for DrillKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "DrillKey(public {:02x?}, secret hidden)",
            self.public()
        )
    }
}

impl DrillKey {
    /// A key from its 32-byte seed.
    pub fn from_seed(seed: [u8; 32]) -> DrillKey {
        DrillKey {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    /// Reads the key file at `path`.
    pub fn load(path: &Path) -> Result<DrillKey, DrillKeyError> {
        let file = fs::File::open(path).map_err(|_error| DrillKeyError::Unreadable)?;
        let mut text = String::new();
        let _count = file
            .take(KEY_FILE_BYTES_MAX)
            .read_to_string(&mut text)
            .map_err(|_error| DrillKeyError::Unreadable)?;
        let mut lines = text.lines();
        if lines.next() != Some(DRILL_KEY_HEADER) {
            return Err(DrillKeyError::Malformed);
        }
        let seed = parse_hex32(lines.next().unwrap_or("")).ok_or(DrillKeyError::Malformed)?;
        Ok(DrillKey::from_seed(seed))
    }

    /// Writes a new random key file at `path`, create-only and synced.
    pub fn write_new(path: &Path) -> Result<DrillKey, DrillKeyError> {
        let mut seed = [0_u8; 32];
        getrandom::fill(&mut seed).map_err(|_error| DrillKeyError::NoRandomness)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|_error| DrillKeyError::NotWritten)?;
        let text = format!("{DRILL_KEY_HEADER}\n{}\n", smriti_store::to_hex(&seed));
        file.write_all(text.as_bytes())
            .and_then(|()| file.sync_all())
            .map_err(|_error| DrillKeyError::NotWritten)?;
        Ok(DrillKey::from_seed(seed))
    }

    /// The public key, which verifies this key's records.
    pub fn public(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    pub(crate) fn signing(&self) -> &SigningKey {
        &self.signing
    }
}

/// The verifying key of `public`, if it is a valid point.
pub(crate) fn verifying(public: &[u8; 32]) -> Option<VerifyingKey> {
    VerifyingKey::from_bytes(public).ok()
}

/// 64 hexadecimal digits as 32 bytes.
pub fn parse_hex32(text: &str) -> Option<[u8; 32]> {
    let digits = text.trim().as_bytes();
    if digits.len() != 64 {
        return None;
    }
    let mut bytes = [0_u8; 32];
    for (slot, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}
