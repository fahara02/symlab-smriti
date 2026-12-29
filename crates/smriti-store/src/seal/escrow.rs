//! Key escrow: a seal key kept again, sealed under a key derived from a person's passphrase, so
//! the loss of the key file is not the loss of every sealed copy. The bundle is a few lines of
//! text; its key id is in clear, so the engine can see that a place's key has its bundle
//! without asking for the passphrase. Argon2id derives the wrapping key; XChaCha20-Poly1305
//! seals the key with the lines above the nonce as associated data, so a changed id, salt or
//! cost is refused like a changed key.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use super::key::{PlaceLocation, SealKey, check_apart_of, write_key_file};
use crate::digest::sha256_bytes;
use crate::error::{PlaceError, SealFault};
use crate::ids::{Sha256Bytes, to_hex};

/// The first line of an escrow bundle.
pub const ESCROW_FILE_HEADER: &str = "smriti-seal-escrow 1";
/// The fewest bytes of a passphrase that may seal a bundle.
pub const PASSPHRASE_BYTES_MIN: usize = 12;
/// The longest bundle read.
const ESCROW_FILE_BYTES_MAX: u64 = 2_048;
/// The most memory (KiB) a bundle may ask the derivation for: 1 GiB.
const MEMORY_KIB_MAX: u32 = 1_048_576;
/// The most passes a bundle may ask for.
const PASSES_MAX: u32 = 16;
/// The most lanes a bundle may ask for.
const LANES_MAX: u32 = 8;

/// A person's passphrase, wiped from memory when dropped and never printed.
pub struct Passphrase(Zeroizing<Vec<u8>>);

impl Passphrase {
    /// The passphrase in `text`, without a final line end; an empty one is refused.
    pub fn new(text: String) -> Result<Passphrase, PlaceError> {
        let text = Zeroizing::new(text);
        let trimmed = text.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return Err(PlaceError::Sealing(SealFault::PassphraseTooShort));
        }
        Ok(Passphrase(Zeroizing::new(trimmed.as_bytes().to_vec())))
    }

    fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for Passphrase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Passphrase(hidden)")
    }
}

/// What the derivation of the wrapping key costs: Argon2id's memory, passes and lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EscrowCost {
    /// Memory in KiB.
    pub memory_kib: u32,
    /// Passes over the memory.
    pub passes: u32,
    /// Lanes.
    pub lanes: u32,
}

impl Default for EscrowCost {
    /// 64 MiB, three passes, one lane.
    fn default() -> Self {
        EscrowCost {
            memory_kib: 65_536,
            passes: 3,
            lanes: 1,
        }
    }
}

/// A bundle as read: everything in clear, and the sealed key.
struct Bundle {
    id: [u8; 8],
    cost: EscrowCost,
    salt: [u8; 16],
    nonce: [u8; 24],
    sealed: [u8; 48],
}

impl Bundle {
    /// The lines in clear above the nonce: the associated data of the seal.
    fn clear_lines(&self) -> String {
        let EscrowCost {
            memory_kib,
            passes,
            lanes,
        } = self.cost;
        format!(
            "{ESCROW_FILE_HEADER}\nkey {}\nargon2id {memory_kib} {passes} {lanes}\nsalt {}\n",
            to_hex(&self.id),
            to_hex(&self.salt)
        )
    }

    fn text(&self) -> String {
        let clear = self.clear_lines();
        let nonce = to_hex(&self.nonce);
        format!("{clear}nonce {nonce}\nsealed {}\n", to_hex(&self.sealed))
    }
}

fn seal(fault: SealFault) -> PlaceError {
    PlaceError::Sealing(fault)
}

/// Writes an escrow bundle of `key` to `path`, create-only and synced, at the usual cost; the
/// bundle's SHA-256 comes back. A passphrase shorter than [`PASSPHRASE_BYTES_MIN`] is refused.
pub fn write_escrow(
    key: &SealKey,
    passphrase: &Passphrase,
    path: &Path,
) -> Result<Sha256Bytes, PlaceError> {
    write_escrow_with(key, passphrase, path, EscrowCost::default())
}

/// [`write_escrow`] at the given cost.
pub fn write_escrow_with(
    key: &SealKey,
    passphrase: &Passphrase,
    path: &Path,
    cost: EscrowCost,
) -> Result<Sha256Bytes, PlaceError> {
    if passphrase.bytes().len() < PASSPHRASE_BYTES_MIN {
        return Err(seal(SealFault::PassphraseTooShort));
    }
    let mut bundle = new_bundle(key, cost)?;
    let wrapping = derive(passphrase, &bundle)?;
    let aad = bundle.clear_lines();
    let message = Payload {
        msg: key.bytes().as_slice(),
        aad: aad.as_bytes(),
    };
    let sealed = cipher(&wrapping)
        .encrypt(&XNonce::from(bundle.nonce), message)
        .map_err(|_error| seal(SealFault::EscrowMalformed))?;
    bundle.sealed = <[u8; 48]>::try_from(sealed.as_slice())
        .map_err(|_error| PlaceError::Internal("sealed key is not 48 bytes"))?;
    let text = bundle.text();
    write_create_new(path, text.as_bytes())?;
    Ok(sha256_bytes(text.as_bytes()))
}

/// A bundle for `key` with a fresh salt and nonce, its sealed key not yet filled in.
fn new_bundle(key: &SealKey, cost: EscrowCost) -> Result<Bundle, PlaceError> {
    let mut salt = [0_u8; 16];
    let mut nonce = [0_u8; 24];
    getrandom::fill(&mut salt)
        .and_then(|()| getrandom::fill(&mut nonce))
        .map_err(|_error| seal(SealFault::NoRandomness))?;
    Ok(Bundle {
        id: key.id(),
        cost,
        salt,
        nonce,
        sealed: [0; 48],
    })
}

/// The key id written in clear in the bundle at `path`; no passphrase is needed. A bundle that
/// is not there is [`SealFault::EscrowMissing`].
pub fn escrow_key_id(path: &Path) -> Result<[u8; 8], PlaceError> {
    read_bundle(path).map(|bundle| bundle.id)
}

/// Checks, without the passphrase, that the bundle at `bundle` is there, lies outside the place
/// and names `key`: [`SealFault::EscrowMissing`], [`SealFault::EscrowOnSamePlace`] or
/// [`SealFault::EscrowMismatch`] otherwise.
pub fn check_escrow(
    bundle: &Path,
    key: &SealKey,
    place: PlaceLocation<'_>,
) -> Result<(), PlaceError> {
    let id = escrow_key_id(bundle)?;
    check_apart_of(
        bundle,
        place,
        SealFault::EscrowMissing,
        SealFault::EscrowOnSamePlace,
    )?;
    if id != key.id() {
        return Err(seal(SealFault::EscrowMismatch));
    }
    Ok(())
}

/// The key sealed in the bundle at `path`, opened with `passphrase`. A wrong passphrase, or a
/// bundle changed anywhere, is [`SealFault::WrongPassphrase`].
pub fn open_escrow(path: &Path, passphrase: &Passphrase) -> Result<SealKey, PlaceError> {
    let bundle = read_bundle(path)?;
    let wrapping = derive(passphrase, &bundle)?;
    let aad = bundle.clear_lines();
    let message = Payload {
        msg: bundle.sealed.as_slice(),
        aad: aad.as_bytes(),
    };
    let opened = cipher(&wrapping)
        .decrypt(&XNonce::from(bundle.nonce), message)
        .map_err(|_error| seal(SealFault::WrongPassphrase))?;
    let opened = Zeroizing::new(opened);
    let bytes = <[u8; 32]>::try_from(opened.as_slice())
        .map_err(|_error| seal(SealFault::EscrowMalformed))?;
    let key = SealKey::from_bytes(bytes);
    if key.id() != bundle.id {
        return Err(seal(SealFault::EscrowMismatch));
    }
    Ok(key)
}

/// Opens the bundle at `bundle` and writes its key to a new key file at `key_file`.
pub fn restore_key_file(
    bundle: &Path,
    passphrase: &Passphrase,
    key_file: &Path,
) -> Result<SealKey, PlaceError> {
    let key = open_escrow(bundle, passphrase)?;
    write_key_file(key_file, &key)?;
    Ok(key)
}

/// The wrapping key for `bundle`'s salt and cost.
fn derive(passphrase: &Passphrase, bundle: &Bundle) -> Result<Zeroizing<[u8; 32]>, PlaceError> {
    let cost = bundle.cost;
    let params = Params::new(cost.memory_kib, cost.passes, cost.lanes, Some(32))
        .map_err(|_error| seal(SealFault::EscrowMalformed))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut out = Zeroizing::new([0_u8; 32]);
    argon
        .hash_password_into(passphrase.bytes(), &bundle.salt, &mut *out)
        .map_err(|_error| seal(SealFault::EscrowMalformed))?;
    Ok(out)
}

fn cipher(wrapping: &[u8; 32]) -> XChaCha20Poly1305 {
    XChaCha20Poly1305::new(&(*wrapping).into())
}

/// Writes `bytes` to a new file at `path`, synced.
fn write_create_new(path: &Path, bytes: &[u8]) -> Result<(), PlaceError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(PlaceError::io("create escrow bundle"))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(PlaceError::io("write escrow bundle"))
}

/// Reads and parses the bundle at `path`.
fn read_bundle(path: &Path) -> Result<Bundle, PlaceError> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(seal(SealFault::EscrowMissing));
        }
        Err(error) => return Err(PlaceError::io("open escrow bundle")(error)),
    };
    let mut text = String::new();
    let _count = file
        .take(ESCROW_FILE_BYTES_MAX)
        .read_to_string(&mut text)
        .map_err(|_error| seal(SealFault::EscrowMalformed))?;
    parse_bundle(&text).ok_or(seal(SealFault::EscrowMalformed))
}

/// The bundle in `text`, read strictly: six lines, in order.
fn parse_bundle(text: &str) -> Option<Bundle> {
    let lines: Vec<&str> = text.lines().collect();
    let [header, id, cost, salt, nonce, sealed] = lines.as_slice() else {
        return None;
    };
    if *header != ESCROW_FILE_HEADER {
        return None;
    }
    Some(Bundle {
        id: hex_field(id, "key ")?,
        cost: parse_cost(cost.strip_prefix("argon2id ")?)?,
        salt: hex_field(salt, "salt ")?,
        nonce: hex_field(nonce, "nonce ")?,
        sealed: hex_field(sealed, "sealed ")?,
    })
}

/// The bytes after `name` on a line.
fn hex_field<const N: usize>(line: &str, name: &str) -> Option<[u8; N]> {
    hex_bytes(line.strip_prefix(name)?)
}

/// `<memory KiB> <passes> <lanes>`, each within its bound.
fn parse_cost(text: &str) -> Option<EscrowCost> {
    let mut words = text.split(' ').map(str::parse::<u32>);
    let cost = EscrowCost {
        memory_kib: words.next()?.ok()?,
        passes: words.next()?.ok()?,
        lanes: words.next()?.ok()?,
    };
    let within = cost.memory_kib <= MEMORY_KIB_MAX
        && (1..=PASSES_MAX).contains(&cost.passes)
        && (1..=LANES_MAX).contains(&cost.lanes);
    (words.next().is_none() && within).then_some(cost)
}

/// Exactly `2 * N` lowercase or uppercase hexadecimal digits.
fn hex_bytes<const N: usize>(digits: &str) -> Option<[u8; N]> {
    let (pairs, rest) = digits.as_bytes().as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let mut bytes = [0_u8; N];
    for (slot, pair) in bytes.iter_mut().zip(pairs) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-SEAL-005
    #[test]
    fn a_bundle_reads_back_strictly() {
        let bundle = Bundle {
            id: [7; 8],
            cost: EscrowCost::default(),
            salt: [1; 16],
            nonce: [2; 24],
            sealed: [3; 48],
        };
        let text = bundle.text();
        let read = parse_bundle(&text).unwrap();
        assert_eq!(read.text(), text);
        assert!(parse_bundle(&text.replace("argon2id 65536", "argon2id 9999999")).is_none());
        assert!(parse_bundle(&text.replace("key 07", "key 0")).is_none());
        assert!(parse_bundle(&format!("{text}extra\n")).is_none());
        assert!(parse_bundle(&text.replace(ESCROW_FILE_HEADER, "smriti-seal-escrow 2")).is_none());
    }

    #[test]
    fn a_passphrase_is_never_printed() {
        let passphrase = Passphrase::new("a very secret phrase\n".to_owned()).unwrap();
        assert_eq!(passphrase.bytes(), b"a very secret phrase");
        assert!(!format!("{passphrase:?}").contains("secret"));
        assert!(Passphrase::new("\r\n".to_owned()).is_err());
    }
}
