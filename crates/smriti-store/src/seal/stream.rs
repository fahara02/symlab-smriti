//! The sealed file format, version 1, and its two streams. A 64-byte header — magic, key id,
//! chunk size, a random 19-byte nonce prefix — then chunks of 64 KiB of plain bytes, each
//! sealed by XChaCha20-Poly1305 with the nonce `prefix ‖ chunk number ‖ last flag` and the
//! header as associated data (the STREAM construction). A changed, cut, reordered or extended
//! file fails authentication; the last chunk is marked, so a cut at a chunk boundary is seen.

use std::io::{self, Read};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};

use super::key::SealKey;
use crate::error::SealFault;
use crate::ids::Sha256Bytes;

/// The first bytes of every sealed file.
pub const MAGIC: &[u8; 16] = b"smriti-sealed-1\n";
/// The header's length.
pub const HEADER_BYTES: u64 = 64;
/// Plain bytes per chunk.
pub const CHUNK_BYTES: u32 = 65_536;
/// The tag added to every chunk.
pub const TAG_BYTES: u32 = 16;

/// The plain size of a sealed file of `sealed` bytes; `None` if no sealed file has that size.
pub fn plain_size(sealed: u64) -> Option<u64> {
    let body = sealed.checked_sub(HEADER_BYTES)?;
    let per_chunk = u64::from(CHUNK_BYTES.checked_add(TAG_BYTES)?);
    let chunks = body
        .checked_add(per_chunk.checked_sub(1)?)?
        .checked_div(per_chunk)?;
    if chunks == 0 {
        return None;
    }
    body.checked_sub(chunks.checked_mul(u64::from(TAG_BYTES))?)
}

/// A sealing failure carried inside an `io::Error`.
pub fn fault_error(fault: SealFault) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, SealedIo(fault))
}

/// The fault inside an `io::Error` made by [`fault_error`].
pub fn fault_of(error: &io::Error) -> Option<SealFault> {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SealedIo>())
        .map(|sealed| sealed.0)
}

/// The error type carried inside `io::Error`.
#[derive(Debug)]
struct SealedIo(SealFault);

impl std::fmt::Display for SealedIo {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "sealing: {:?}", self.0)
    }
}

impl std::error::Error for SealedIo {}

fn header(key: &SealKey, prefix: &[u8; 19]) -> [u8; 64] {
    let mut header = [0_u8; 64];
    let chunk = CHUNK_BYTES.to_be_bytes();
    let id = key.id();
    let parts = MAGIC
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

/// Reads up to `limit` bytes into `buffer` (cleared first); fewer only at the end.
fn fill(source: &mut dyn Read, buffer: &mut Vec<u8>, limit: u64) -> io::Result<()> {
    buffer.clear();
    let _count = source.take(limit).read_to_end(buffer)?;
    Ok(())
}

/// Turns a plain stream into a sealed one, hashing the plain bytes on the way.
pub struct SealingReader<'a> {
    source: &'a mut dyn Read,
    cipher: XChaCha20Poly1305,
    header: [u8; 64],
    prefix: [u8; 19],
    out: Vec<u8>,
    at: usize,
    number: u32,
    lookahead: Option<u8>,
    done: bool,
    hasher: Sha256,
    plain_size: u64,
}

impl<'a> SealingReader<'a> {
    /// Seals `source` with `key` under a fresh random nonce prefix.
    pub fn new(source: &'a mut dyn Read, key: &SealKey) -> Result<SealingReader<'a>, SealFault> {
        let mut prefix = [0_u8; 19];
        getrandom::fill(&mut prefix).map_err(|_error| SealFault::NoRandomness)?;
        let header = header(key, &prefix);
        Ok(SealingReader {
            source,
            cipher: XChaCha20Poly1305::new(&(*key.bytes()).into()),
            out: header.to_vec(),
            header,
            prefix,
            at: 0,
            number: 0,
            lookahead: None,
            done: false,
            hasher: Sha256::new(),
            plain_size: 0,
        })
    }

    /// The plain bytes' size and SHA-256, once the stream was read to its end.
    pub fn plain(&self) -> Option<(u64, Sha256Bytes)> {
        if !self.done || self.at < self.out.len() {
            return None;
        }
        let digest = self.hasher.clone().finalize();
        <Sha256Bytes>::try_from(digest.as_slice())
            .ok()
            .map(|sha256| (self.plain_size, sha256))
    }

    /// Seals the next chunk into `out`.
    fn next_chunk(&mut self) -> io::Result<()> {
        let mut plain = Vec::with_capacity(usize::try_from(CHUNK_BYTES).unwrap_or(65_536));
        plain.extend(self.lookahead.take());
        let wanted = u64::from(CHUNK_BYTES).saturating_sub(u64::try_from(plain.len()).unwrap_or(0));
        let mut more = Vec::new();
        fill(self.source, &mut more, wanted)?;
        plain.extend_from_slice(&more);
        let mut peek = Vec::new();
        if u64::try_from(more.len()).unwrap_or(0) == wanted {
            fill(self.source, &mut peek, 1)?;
        }
        self.lookahead = peek.first().copied();
        let last = self.lookahead.is_none();
        self.hasher.update(&plain);
        let length = u64::try_from(plain.len()).unwrap_or(u64::MAX);
        self.plain_size = self.plain_size.saturating_add(length);
        let payload = Payload {
            msg: &plain,
            aad: &self.header,
        };
        let sealed = self
            .cipher
            .encrypt(&nonce(&self.prefix, self.number, last), payload)
            .map_err(|_error| fault_error(SealFault::Tampered))?;
        self.number = self
            .number
            .checked_add(1)
            .ok_or_else(|| io::Error::other("too many chunks"))?;
        self.out = sealed;
        self.at = 0;
        self.done = last;
        Ok(())
    }
}

impl Read for SealingReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.at >= self.out.len() {
            if self.done {
                return Ok(0);
            }
            self.next_chunk()?;
        }
        let rest = self.out.get(self.at..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(rest.iter()) {
            *slot = *byte;
        }
        self.at = self.at.saturating_add(count);
        Ok(count)
    }
}

/// Turns a sealed stream back into the plain one, refusing any change.
pub struct OpeningReader {
    source: Box<dyn Read + Send>,
    cipher: XChaCha20Poly1305,
    header: [u8; 64],
    prefix: [u8; 19],
    out: Vec<u8>,
    at: usize,
    number: u32,
    lookahead: Option<u8>,
    done: bool,
}

impl OpeningReader {
    /// Reads and checks the header of `source`.
    pub fn new(mut source: Box<dyn Read + Send>, key: &SealKey) -> io::Result<OpeningReader> {
        let mut header = [0_u8; 64];
        source.read_exact(&mut header).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                fault_error(SealFault::NotSealed)
            } else {
                error
            }
        })?;
        let mut prefix = [0_u8; 19];
        for (slot, byte) in prefix.iter_mut().zip(header.iter().skip(28)) {
            *slot = *byte;
        }
        if header != self::header(key, &prefix) {
            let magic_ok = header.get(..16) == Some(&MAGIC[..]);
            let key_differs = header.get(16..24) != Some(&key.id()[..]);
            let fault = if magic_ok && key_differs {
                SealFault::WrongKey
            } else {
                SealFault::NotSealed
            };
            return Err(fault_error(fault));
        }
        Ok(OpeningReader {
            source,
            cipher: XChaCha20Poly1305::new(&(*key.bytes()).into()),
            header,
            prefix,
            out: Vec::new(),
            at: 0,
            number: 0,
            lookahead: None,
            done: false,
        })
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let whole = u64::from(CHUNK_BYTES.saturating_add(TAG_BYTES));
        let mut sealed = Vec::new();
        sealed.extend(self.lookahead.take());
        let wanted = whole.saturating_sub(u64::try_from(sealed.len()).unwrap_or(0));
        let mut more = Vec::new();
        fill(&mut self.source, &mut more, wanted)?;
        sealed.extend_from_slice(&more);
        let mut peek = Vec::new();
        if u64::try_from(more.len()).unwrap_or(0) == wanted {
            fill(&mut self.source, &mut peek, 1)?;
        }
        self.lookahead = peek.first().copied();
        let last = self.lookahead.is_none();
        if sealed.len() < usize::try_from(TAG_BYTES).unwrap_or(16) {
            return Err(fault_error(SealFault::Truncated));
        }
        let payload = Payload {
            msg: &sealed,
            aad: &self.header,
        };
        let plain = self
            .cipher
            .decrypt(&nonce(&self.prefix, self.number, last), payload)
            .map_err(|_error| fault_error(SealFault::Tampered))?;
        self.number = self
            .number
            .checked_add(1)
            .ok_or_else(|| io::Error::other("too many chunks"))?;
        self.out = plain;
        self.at = 0;
        self.done = last;
        Ok(())
    }
}

impl Read for OpeningReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        while self.at >= self.out.len() {
            if self.done {
                return Ok(0);
            }
            self.next_chunk()?;
        }
        let rest = self.out.get(self.at..).unwrap_or_default();
        let count = rest.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(rest.iter()) {
            *slot = *byte;
        }
        self.at = self.at.saturating_add(count);
        Ok(count)
    }
}

#[cfg(test)]
#[allow(clippy::as_conversions, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn seal(plain: &[u8], key: &SealKey) -> Vec<u8> {
        let mut source = plain;
        let mut reader = SealingReader::new(&mut source, key).unwrap();
        let mut sealed = Vec::new();
        let _count = reader.read_to_end(&mut sealed).unwrap();
        assert_eq!(reader.plain().unwrap().0, plain.len() as u64);
        sealed
    }

    fn open(sealed: Vec<u8>, key: &SealKey) -> io::Result<Vec<u8>> {
        let mut reader = OpeningReader::new(Box::new(io::Cursor::new(sealed)), key)?;
        let mut plain = Vec::new();
        let _count = reader.read_to_end(&mut plain)?;
        Ok(plain)
    }

    // covers: REQ-SEAL-002
    #[test]
    fn round_trips_at_chunk_edges() {
        let key = SealKey::from_bytes([7; 32]);
        let chunk = CHUNK_BYTES as usize;
        for size in [0, 1, chunk - 1, chunk, chunk + 1, 2 * chunk, 2 * chunk + 5] {
            let plain: Vec<u8> = (0..size).map(|at| (at % 251) as u8).collect();
            let sealed = seal(&plain, &key);
            assert_eq!(
                plain_size(sealed.len() as u64),
                Some(size as u64),
                "size {size}"
            );
            assert_eq!(open(sealed, &key).unwrap(), plain, "size {size}");
        }
    }

    // covers: REQ-SEAL-004
    #[test]
    fn changes_cuts_and_wrong_keys_are_refused() {
        let key = SealKey::from_bytes([7; 32]);
        let plain = vec![3_u8; 2 * CHUNK_BYTES as usize + 9];
        let sealed = seal(&plain, &key);
        let mut flipped = sealed.clone();
        flipped[100] ^= 1;
        let fault = open(flipped, &key).unwrap_err();
        assert_eq!(fault_of(&fault), Some(SealFault::Tampered));
        let whole_chunk = (CHUNK_BYTES + TAG_BYTES) as usize;
        let cut = sealed[..HEADER_BYTES as usize + whole_chunk].to_vec();
        assert_eq!(
            fault_of(&open(cut, &key).unwrap_err()),
            Some(SealFault::Tampered)
        );
        let other = SealKey::from_bytes([8; 32]);
        let wrong = open(sealed.clone(), &other).unwrap_err();
        assert_eq!(fault_of(&wrong), Some(SealFault::WrongKey));
        let plain_file = open(b"not sealed at all, just bytes".repeat(4), &key).unwrap_err();
        assert_eq!(fault_of(&plain_file), Some(SealFault::NotSealed));
    }
}
