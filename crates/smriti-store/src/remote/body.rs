//! The body of an HTTP/1.1 response, read as a stream: by `Content-Length`, by chunks, or to
//! the end of the connection. Lines of the framing are bounded; nothing is read whole.

use std::io::{self, BufRead, BufReader, Read};
use std::net::TcpStream;

/// The longest line of chunk framing (size line or trailer) read.
const FRAMING_LINE_MAX: u64 = 4_096;

/// How the body is delimited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Framing {
    /// No body (a `HEAD` answer, `204`, `304`).
    Empty,
    /// Exactly this many bytes.
    Length(u64),
    /// `Transfer-Encoding: chunked`.
    Chunked,
    /// Until the server closes the connection.
    UntilClose,
}

/// Where a chunked body stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChunkState {
    /// The next thing is a chunk-size line.
    SizeLine,
    /// This many bytes of the current chunk are left, then its CRLF.
    Data(u64),
    /// The last chunk and its trailers were read.
    Done,
}

/// A response body as a stream.
pub struct BodyReader {
    stream: BufReader<TcpStream>,
    framing: Framing,
    left: u64,
    chunk: ChunkState,
}

impl BodyReader {
    /// A body read from `stream` by `framing`.
    pub fn new(stream: BufReader<TcpStream>, framing: Framing) -> BodyReader {
        let left = match framing {
            Framing::Length(length) => length,
            Framing::Empty | Framing::Chunked | Framing::UntilClose => 0,
        };
        BodyReader {
            stream,
            framing,
            left,
            chunk: ChunkState::SizeLine,
        }
    }

    /// Reads at most `limit` bytes of the body; `None` if it is longer.
    pub fn read_capped(&mut self, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        let _count = self
            .by_ref()
            .take(limit.saturating_add(1))
            .read_to_end(&mut bytes)?;
        let length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Ok((length <= limit).then_some(bytes))
    }

    fn read_length(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return Ok(0);
        }
        let room = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let slot = buffer.get_mut(..room).unwrap_or_default();
        let count = self.stream.read(slot)?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "body cut short",
            ));
        }
        self.left = self
            .left
            .saturating_sub(u64::try_from(count).unwrap_or(u64::MAX));
        Ok(count)
    }

    fn read_chunked(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.chunk {
                ChunkState::Done => return Ok(0),
                ChunkState::SizeLine => self.chunk = self.next_chunk()?,
                ChunkState::Data(0) => {
                    self.expect_line_end()?;
                    self.chunk = ChunkState::SizeLine;
                }
                ChunkState::Data(left) => return self.read_chunk_data(buffer, left),
            }
        }
    }

    fn read_chunk_data(&mut self, buffer: &mut [u8], left: u64) -> io::Result<usize> {
        let room = usize::try_from(left)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let slot = buffer.get_mut(..room).unwrap_or_default();
        let count = self.stream.read(slot)?;
        if count == 0 && room > 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "chunk cut short",
            ));
        }
        let read = u64::try_from(count).unwrap_or(u64::MAX);
        self.chunk = ChunkState::Data(left.saturating_sub(read));
        Ok(count)
    }

    /// Reads a chunk-size line; the last chunk's trailers are read to their end.
    fn next_chunk(&mut self) -> io::Result<ChunkState> {
        let line = self.framing_line()?;
        let digits = line.split(';').next().unwrap_or("").trim();
        let size = u64::from_str_radix(digits, 16)
            .map_err(|_bad| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
        if size > 0 {
            return Ok(ChunkState::Data(size));
        }
        while !self.framing_line()?.is_empty() {}
        Ok(ChunkState::Done)
    }

    fn expect_line_end(&mut self) -> io::Result<()> {
        if self.framing_line()?.is_empty() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "chunk without CRLF",
            ))
        }
    }

    fn framing_line(&mut self) -> io::Result<String> {
        read_line(&mut self.stream, FRAMING_LINE_MAX)
    }
}

impl Read for BodyReader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.framing {
            Framing::Empty => Ok(0),
            Framing::Length(_) => self.read_length(buffer),
            Framing::Chunked => self.read_chunked(buffer),
            Framing::UntilClose => self.stream.read(buffer),
        }
    }
}

/// Reads one line ending in LF (a CR before it dropped), at most `limit` bytes.
pub fn read_line(stream: &mut BufReader<TcpStream>, limit: u64) -> io::Result<String> {
    let mut bytes = Vec::new();
    let _count = stream.by_ref().take(limit).read_until(b'\n', &mut bytes)?;
    if bytes.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "line too long or cut",
        ));
    }
    let _newline = bytes.pop();
    if bytes.last() == Some(&b'\r') {
        let _carriage = bytes.pop();
    }
    String::from_utf8(bytes).map_err(|_bad| io::Error::new(io::ErrorKind::InvalidData, "not text"))
}
