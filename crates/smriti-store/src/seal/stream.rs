//! The two streams of a sealed file, whatever its format: a [`SealingReader`] turns plain
//! bytes into a 64-byte header and sealed chunks, an [`OpeningReader`] turns them back and
//! refuses any change. In both formats a chunk holds 64 KiB of plain bytes and a 16-byte tag,
//! and the last chunk is marked (a cut at a chunk boundary is seen), so the sealed size alone
//! gives the plain size. What seals a chunk is the format's [`ChunkCipher`].

use std::io::{self, Read};

use sha2::{Digest, Sha256};

use crate::error::SealFault;
use crate::ids::Sha256Bytes;

/// The header's length, in both formats.
pub const HEADER_BYTES: u64 = 64;
/// Plain bytes per chunk.
pub const CHUNK_BYTES: u32 = 65_536;
/// The tag added to every chunk.
pub const TAG_BYTES: u32 = 16;

/// Seals and opens the chunks of one file. `number` counts from 0; `last` marks the last chunk.
pub(crate) trait ChunkCipher: Send {
    /// The sealed chunk of `plain`.
    fn seal(&self, number: u32, last: bool, plain: &[u8]) -> Result<Vec<u8>, SealFault>;
    /// The plain bytes of `sealed`; [`SealFault::Tampered`] when it does not authenticate.
    fn open(&self, number: u32, last: bool, sealed: &[u8]) -> Result<Vec<u8>, SealFault>;
}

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

/// Reads the next `whole` bytes of a stream into a chunk, with the byte read ahead before it,
/// and reads one byte further to know whether this chunk is the last.
struct Chunker {
    lookahead: Option<u8>,
}

impl Chunker {
    /// The next chunk of at most `whole` bytes, and whether it is the last.
    fn next(&mut self, source: &mut dyn Read, whole: u64) -> io::Result<(Vec<u8>, bool)> {
        let mut chunk = Vec::with_capacity(usize::try_from(whole).unwrap_or(65_552));
        chunk.extend(self.lookahead.take());
        let wanted = whole.saturating_sub(u64::try_from(chunk.len()).unwrap_or(0));
        let got = source.take(wanted).read_to_end(&mut chunk)?;
        let mut peek = [0_u8; 1];
        if u64::try_from(got).unwrap_or(0) == wanted && read_one(source, &mut peek)? {
            let [byte] = peek;
            self.lookahead = Some(byte);
        }
        Ok((chunk, self.lookahead.is_none()))
    }
}

/// Reads one byte, retrying an interrupted read; false at the end.
fn read_one(source: &mut dyn Read, byte: &mut [u8; 1]) -> io::Result<bool> {
    loop {
        match source.read(byte) {
            Ok(count) => return Ok(count == 1),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// Copies from `out[at..]` into `buffer`; the count copied.
fn give(out: &[u8], at: &mut usize, buffer: &mut [u8]) -> usize {
    let rest = out.get(*at..).unwrap_or_default();
    let count = rest.len().min(buffer.len());
    for (slot, byte) in buffer.iter_mut().zip(rest.iter()) {
        *slot = *byte;
    }
    *at = at.saturating_add(count);
    count
}

/// The chunk number after `number`.
fn following(number: u32) -> io::Result<u32> {
    number
        .checked_add(1)
        .ok_or_else(|| io::Error::other("too many chunks"))
}

/// Turns a plain stream into a sealed one, hashing the plain bytes on the way.
pub struct SealingReader<'a> {
    source: &'a mut dyn Read,
    cipher: Box<dyn ChunkCipher>,
    chunker: Chunker,
    out: Vec<u8>,
    at: usize,
    number: u32,
    done: bool,
    hasher: Sha256,
    plain_size: u64,
}

impl<'a> SealingReader<'a> {
    /// Seals `source` after `header` with `cipher`.
    pub(crate) fn new(
        source: &'a mut dyn Read,
        header: [u8; 64],
        cipher: Box<dyn ChunkCipher>,
    ) -> SealingReader<'a> {
        SealingReader {
            source,
            cipher,
            chunker: Chunker { lookahead: None },
            out: header.to_vec(),
            at: 0,
            number: 0,
            done: false,
            hasher: Sha256::new(),
            plain_size: 0,
        }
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
        let (plain, last) = self.chunker.next(self.source, u64::from(CHUNK_BYTES))?;
        self.hasher.update(&plain);
        let length = u64::try_from(plain.len()).unwrap_or(u64::MAX);
        self.plain_size = self.plain_size.saturating_add(length);
        self.out = self
            .cipher
            .seal(self.number, last, &plain)
            .map_err(fault_error)?;
        self.number = following(self.number)?;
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
        Ok(give(&self.out, &mut self.at, buffer))
    }
}

/// Reads the 64-byte header of a sealed stream; a stream shorter than that is not sealed.
pub(crate) fn read_header(source: &mut dyn Read) -> io::Result<[u8; 64]> {
    let mut header = [0_u8; 64];
    source.read_exact(&mut header).map_err(|error| {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            fault_error(SealFault::NotSealed)
        } else {
            error
        }
    })?;
    Ok(header)
}

/// Turns a sealed stream (its header already read) back into the plain one, refusing any change.
pub struct OpeningReader {
    source: Box<dyn Read + Send>,
    cipher: Box<dyn ChunkCipher>,
    chunker: Chunker,
    out: Vec<u8>,
    at: usize,
    number: u32,
    done: bool,
}

impl OpeningReader {
    /// Opens the chunks of `source`, whose header was read, with `cipher`.
    pub(crate) fn new(source: Box<dyn Read + Send>, cipher: Box<dyn ChunkCipher>) -> OpeningReader {
        OpeningReader {
            source,
            cipher,
            chunker: Chunker { lookahead: None },
            out: Vec::new(),
            at: 0,
            number: 0,
            done: false,
        }
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let whole = u64::from(CHUNK_BYTES.saturating_add(TAG_BYTES));
        let (sealed, last) = self.chunker.next(&mut self.source, whole)?;
        if sealed.len() < usize::try_from(TAG_BYTES).unwrap_or(16) {
            return Err(fault_error(SealFault::Truncated));
        }
        self.out = self
            .cipher
            .open(self.number, last, &sealed)
            .map_err(fault_error)?;
        self.number = following(self.number)?;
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
        Ok(give(&self.out, &mut self.at, buffer))
    }
}
