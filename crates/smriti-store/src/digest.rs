//! SHA-256 over a stream, with a bounded buffer: the hash every receipt and read-back uses.

use std::io::{self, Read, Write};

use sha2::{Digest, Sha256};

use crate::ids::Sha256Bytes;

/// The buffer used when a caller gives a size of zero.
const BUFFER_BYTES_FALLBACK: usize = 65_536;

/// Reads `reader` to its end and returns its size and SHA-256.
pub fn sha256_of(reader: &mut dyn Read, buffer_bytes: u32) -> io::Result<(u64, Sha256Bytes)> {
    copy_hashing(reader, &mut io::sink(), buffer_bytes)
}

/// Copies `reader` to `writer` to the end, hashing every byte on the way, `buffer_bytes` at a
/// time. Returns the size and the SHA-256 of what was copied.
pub fn copy_hashing(
    reader: &mut dyn Read,
    writer: &mut dyn Write,
    buffer_bytes: u32,
) -> io::Result<(u64, Sha256Bytes)> {
    let length = usize::try_from(buffer_bytes).unwrap_or(BUFFER_BYTES_FALLBACK);
    let mut buffer = vec![0_u8; length.max(1)];
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    loop {
        let count = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        let chunk = buffer
            .get(..count)
            .ok_or_else(|| io::Error::other("short buffer"))?;
        hasher.update(chunk);
        writer.write_all(chunk)?;
        size = size.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
    }
    Ok((size, finish(hasher)?))
}

/// The SHA-256 of a byte slice held in memory.
pub fn sha256_bytes(bytes: &[u8]) -> Sha256Bytes {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    finish(hasher).unwrap_or([0; 32])
}

fn finish(hasher: Sha256) -> io::Result<Sha256Bytes> {
    let output = hasher.finalize();
    <Sha256Bytes>::try_from(output.as_slice()).map_err(|_size| io::Error::other("digest size"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_digest() {
        let (size, digest) = sha256_of(&mut &b"abc"[..], 2).unwrap();
        assert_eq!(size, 3);
        assert_eq!(
            crate::ids::to_hex(&digest),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(sha256_bytes(b"abc"), digest);
    }
}
