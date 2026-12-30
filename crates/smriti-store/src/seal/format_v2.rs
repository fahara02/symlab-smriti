//! The sealed file format 2: one data key per object, AES-256-GCM in 64 KiB chunks.
//!
//! ```text
//! header, 64 bytes, in clear:
//!   0..16   magic "smriti-sealed-2\n"
//!  16..32   data key id (random; names the wrapped key in the host's home)
//!  32..48   salt (random, per file)
//!  48..55   nonce prefix (random, per file)
//!  55..59   plain bytes per chunk, u32 big-endian (65 536)
//!  59..64   zeros
//! then chunks: AES-256-GCM(plain chunk) ‖ 16-byte tag
//! ```
//!
//! The file key is HKDF-SHA256 of the data key with the file's salt, so the many files one data
//! key seals (an object's four files, at every place) each have their own key, as in Tink's
//! AES-GCM-HKDF streaming. The nonce of chunk `i` is `prefix ‖ i (u32 big-endian) ‖ last
//! (1 byte)`, never repeated under one file key. The associated data of every chunk is
//! `header ‖ owner (32) ‖ SHA-256 of the place key (32) ‖ i (4) ‖ last (1)`: the object id
//! (zeros for bookkeeping), where the file lies, the chunk's number and the last-chunk flag,
//! so a chunk moved, cut off, reordered or taken into another file fails authentication.

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::data_key::{DATA_KEY_ID_BYTES, DataKeyId, FileKey};
use super::stream::{CHUNK_BYTES, ChunkCipher};
use crate::error::SealFault;
use crate::key::Key;

/// The first bytes of every sealed file of format 2.
pub const MAGIC_V2: &[u8; 16] = b"smriti-sealed-2\n";
/// What HKDF is told the derived key is for.
const FILE_KEY_INFO: &[u8] = b"smriti-sealed-2 file key";
/// Bytes of the salt and of the nonce prefix.
const SALT_BYTES: usize = 16;
const PREFIX_BYTES: usize = 7;

/// The chunk cipher of one file of format 2.
pub(crate) struct FormatTwo {
    cipher: Aes256Gcm,
    header: [u8; 64],
    owner: [u8; 32],
    place_key: [u8; 32],
    prefix: [u8; PREFIX_BYTES],
}

/// The fields of a header of format 2.
struct Fields {
    id: [u8; DATA_KEY_ID_BYTES],
    salt: [u8; SALT_BYTES],
    prefix: [u8; PREFIX_BYTES],
}

fn header(fields: &Fields) -> [u8; 64] {
    let mut header = [0_u8; 64];
    let chunk = CHUNK_BYTES.to_be_bytes();
    let parts = MAGIC_V2
        .iter()
        .chain(fields.id.iter())
        .chain(fields.salt.iter())
        .chain(fields.prefix.iter())
        .chain(chunk.iter());
    for (slot, byte) in header.iter_mut().zip(parts) {
        *slot = *byte;
    }
    header
}

/// The bytes `found[at..at + N]`.
fn slice<const N: usize>(found: &[u8; 64], at: usize) -> Option<[u8; N]> {
    found.get(at..at.checked_add(N)?)?.try_into().ok()
}

/// The fields of `found`, when it is a header of format 2 this crate writes.
fn fields(found: &[u8; 64]) -> Option<Fields> {
    let fields = Fields {
        id: slice(found, 16)?,
        salt: slice(found, 32)?,
        prefix: slice(found, 48)?,
    };
    (header(&fields) == *found).then_some(fields)
}

/// The data key id of a header of format 2; none for another header.
pub(crate) fn key_id(found: &[u8; 64]) -> Option<DataKeyId> {
    fields(found).map(|fields| DataKeyId(fields.id))
}

/// The SHA-256 of the place key a file lies at.
fn place_key_digest(key: &Key) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"smriti-sealed-2 place key\n");
    hasher.update(key.as_str().as_bytes());
    hasher.finalize().into()
}

/// The AES-256-GCM cipher of the file key: HKDF-SHA256 of the data key and the salt.
fn file_cipher(file: &FileKey, salt: &[u8; SALT_BYTES]) -> Result<Aes256Gcm, SealFault> {
    let derive = Hkdf::<Sha256>::new(Some(salt), file.key.bytes());
    let mut okm = Zeroizing::new([0_u8; 32]);
    derive
        .expand(FILE_KEY_INFO, &mut *okm)
        .map_err(|_error| SealFault::Tampered)?;
    Ok(Aes256Gcm::new(&(*okm).into()))
}

fn nonce(prefix: &[u8; PREFIX_BYTES], number: u32, last: bool) -> [u8; 12] {
    let mut bytes = [0_u8; 12];
    let counter = number.to_be_bytes();
    let flag = [u8::from(last)];
    let parts = prefix.iter().chain(counter.iter()).chain(flag.iter());
    for (slot, byte) in bytes.iter_mut().zip(parts) {
        *slot = *byte;
    }
    bytes
}

impl FormatTwo {
    fn with(file: &FileKey, place_key: &Key, fields: &Fields) -> Result<FormatTwo, SealFault> {
        Ok(FormatTwo {
            cipher: file_cipher(file, &fields.salt)?,
            header: header(fields),
            owner: file.owner.bytes(),
            place_key: place_key_digest(place_key),
            prefix: fields.prefix,
        })
    }

    /// A sealer for a new file at `place_key` with `file`'s data key, under a fresh random
    /// salt and nonce prefix, and the header it begins with.
    pub(crate) fn sealing(
        file: &FileKey,
        place_key: &Key,
    ) -> Result<([u8; 64], FormatTwo), SealFault> {
        let mut fields = Fields {
            id: file.id.0,
            salt: [0; SALT_BYTES],
            prefix: [0; PREFIX_BYTES],
        };
        getrandom::fill(&mut fields.salt)
            .and_then(|()| getrandom::fill(&mut fields.prefix))
            .map_err(|_error| SealFault::NoRandomness)?;
        let format = FormatTwo::with(file, place_key, &fields)?;
        Ok((format.header, format))
    }

    /// The cipher for the file at `place_key` whose header is `found`, with the data key it
    /// names; [`SealFault::NotSealed`] for a header this format does not have.
    pub(crate) fn opening(
        found: &[u8; 64],
        file: &FileKey,
        place_key: &Key,
    ) -> Result<FormatTwo, SealFault> {
        let fields = fields(found).ok_or(SealFault::NotSealed)?;
        if fields.id != file.id.0 {
            return Err(SealFault::WrongKey);
        }
        FormatTwo::with(file, place_key, &fields)
    }

    /// The associated data of chunk `number`.
    fn aad(&self, number: u32, last: bool) -> Vec<u8> {
        let mut aad = Vec::with_capacity(133);
        aad.extend_from_slice(&self.header);
        aad.extend_from_slice(&self.owner);
        aad.extend_from_slice(&self.place_key);
        aad.extend_from_slice(&number.to_be_bytes());
        aad.push(u8::from(last));
        aad
    }
}

impl ChunkCipher for FormatTwo {
    fn seal(&self, number: u32, last: bool, plain: &[u8]) -> Result<Vec<u8>, SealFault> {
        let aad = self.aad(number, last);
        let payload = Payload {
            msg: plain,
            aad: &aad,
        };
        let nonce = nonce(&self.prefix, number, last);
        self.cipher
            .encrypt(&nonce.into(), payload)
            .map_err(|_error| SealFault::Tampered)
    }

    fn open(&self, number: u32, last: bool, sealed: &[u8]) -> Result<Vec<u8>, SealFault> {
        let aad = self.aad(number, last);
        let payload = Payload {
            msg: sealed,
            aad: &aad,
        };
        let nonce = nonce(&self.prefix, number, last);
        self.cipher
            .decrypt(&nonce.into(), payload)
            .map_err(|_error| SealFault::Tampered)
    }
}
