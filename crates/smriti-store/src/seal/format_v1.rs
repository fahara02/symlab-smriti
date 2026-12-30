//! The sealed file format 1, read only: copies sealed by a place's own key before format 2.
//! A 64-byte header — magic, key id, chunk size, a random 19-byte nonce prefix — then chunks
//! sealed by XChaCha20-Poly1305 with the nonce `prefix ‖ chunk number ‖ last flag` and the
//! header as associated data (the STREAM construction). Nothing new is sealed in this format;
//! its sealer is kept for the tests that make old copies.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};

use super::key::SealKey;
use super::stream::{CHUNK_BYTES, ChunkCipher};
use crate::error::SealFault;

/// The first bytes of every sealed file of format 1.
pub const MAGIC_V1: &[u8; 16] = b"smriti-sealed-1\n";

/// The chunk cipher of one file of format 1.
pub(crate) struct FormatOne {
    cipher: XChaCha20Poly1305,
    header: [u8; 64],
    prefix: [u8; 19],
}

/// The header a file sealed with `key` under `prefix` has.
fn header(key: &SealKey, prefix: &[u8; 19]) -> [u8; 64] {
    let mut header = [0_u8; 64];
    let chunk = CHUNK_BYTES.to_be_bytes();
    let id = key.id();
    let parts = MAGIC_V1
        .iter()
        .chain(id.iter())
        .chain(chunk.iter())
        .chain(prefix.iter());
    for (slot, byte) in header.iter_mut().zip(parts) {
        *slot = *byte;
    }
    header
}

fn nonce(prefix: &[u8; 19], number: u32, last: bool) -> XNonce {
    let mut bytes = [0_u8; 24];
    let counter = number.to_be_bytes();
    let flag = [u8::from(last)];
    let parts = prefix.iter().chain(counter.iter()).chain(flag.iter());
    for (slot, byte) in bytes.iter_mut().zip(parts) {
        *slot = *byte;
    }
    XNonce::from(bytes)
}

impl FormatOne {
    /// The cipher for a file of format 1 whose header is `found`, with the place's old `key`:
    /// [`SealFault::WrongKey`] when it names another key, `NotSealed` when it is not format 1.
    pub(crate) fn opening(found: &[u8; 64], key: &SealKey) -> Result<FormatOne, SealFault> {
        let mut prefix = [0_u8; 19];
        for (slot, byte) in prefix.iter_mut().zip(found.iter().skip(28)) {
            *slot = *byte;
        }
        if *found != header(key, &prefix) {
            let magic_ok = found.get(..16) == Some(&MAGIC_V1[..]);
            let key_differs = found.get(16..24) != Some(&key.id()[..]);
            return Err(if magic_ok && key_differs {
                SealFault::WrongKey
            } else {
                SealFault::NotSealed
            });
        }
        Ok(FormatOne {
            cipher: XChaCha20Poly1305::new(&(*key.bytes()).into()),
            header: *found,
            prefix,
        })
    }

    /// A sealer of format 1 under a fixed prefix, and its header: only for tests that need a
    /// copy as an older Smriti sealed it.
    #[cfg(test)]
    pub(crate) fn sealing(key: &SealKey, prefix: [u8; 19]) -> ([u8; 64], FormatOne) {
        let header = header(key, &prefix);
        let cipher = XChaCha20Poly1305::new(&(*key.bytes()).into());
        let format = FormatOne {
            cipher,
            header,
            prefix,
        };
        (header, format)
    }
}

impl ChunkCipher for FormatOne {
    fn seal(&self, number: u32, last: bool, plain: &[u8]) -> Result<Vec<u8>, SealFault> {
        let payload = Payload {
            msg: plain,
            aad: &self.header,
        };
        self.cipher
            .encrypt(&nonce(&self.prefix, number, last), payload)
            .map_err(|_error| SealFault::Tampered)
    }

    fn open(&self, number: u32, last: bool, sealed: &[u8]) -> Result<Vec<u8>, SealFault> {
        let payload = Payload {
            msg: sealed,
            aad: &self.header,
        };
        self.cipher
            .decrypt(&nonce(&self.prefix, number, last), payload)
            .map_err(|_error| SealFault::Tampered)
    }
}
