//! A small HTTP/1.1 client over `std::net`: one connection per request (`Connection: close`),
//! bodies streamed both ways, every head and framing line bounded. Only `http://` is built in.

use std::io::{self, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

use super::body::{BodyReader, Framing, read_line};
use crate::error::{PlaceError, RemoteFault};

/// The longest response head (status line and headers) read, in bytes.
const HEAD_BYTES_MAX: u64 = 65_536;
/// Most headers in one response.
const HEADERS_MAX: usize = 128;

/// Where requests go: `http://host[:port][/base]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    host: String,
    port: u16,
    base: String,
}

impl Endpoint {
    /// Reads `url`. `https://` is refused with [`RemoteFault::SchemeNotSupported`].
    pub fn parse(url: &str) -> Result<Endpoint, PlaceError> {
        if url.starts_with("https://") {
            return Err(PlaceError::Remote(RemoteFault::SchemeNotSupported));
        }
        let rest = url
            .strip_prefix("http://")
            .ok_or(PlaceError::Remote(RemoteFault::BadEndpoint))?;
        let (authority, base) = rest.split_once('/').unwrap_or((rest, ""));
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse::<u16>().ok()),
            None => (authority, Some(80)),
        };
        let fine = !host.is_empty() && host.chars().all(|c| c.is_ascii_graphic() && c != '@');
        match port {
            Some(port) if fine => Ok(Endpoint {
                host: host.to_owned(),
                port,
                base: base.trim_end_matches('/').to_owned(),
            }),
            Some(_) | None => Err(PlaceError::Remote(RemoteFault::BadEndpoint)),
        }
    }

    /// `host` or `host:port`, as the `Host` header carries it.
    pub fn authority(&self) -> String {
        if self.port == 80 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    /// The path below the host, without slashes at its ends; empty for none.
    pub fn base(&self) -> &str {
        &self.base
    }
}

/// The body a request sends.
pub enum Body<'a> {
    /// No body.
    Empty,
    /// Bytes in memory.
    Bytes(&'a [u8]),
    /// A stream of exactly `length` bytes.
    Stream {
        /// The bytes.
        reader: &'a mut dyn Read,
        /// How many.
        length: u64,
    },
}

/// One request. `target` is the encoded path and query (`/a/b?x=1`).
pub struct Request<'a, 'b> {
    /// The method.
    pub method: &'a str,
    /// The encoded path and query.
    pub target: &'a str,
    /// Headers besides `Host`, `Content-Length` and `Connection`.
    pub headers: &'a [(String, String)],
    /// The body.
    pub body: Body<'b>,
}

/// A response: status, headers, and the body as a stream.
pub struct Response {
    /// The status code.
    pub status: u16,
    headers: Vec<(String, String)>,
    body: BodyReader,
}

impl Response {
    /// The first header named `name` (any case).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(seen, _value)| seen.eq_ignore_ascii_case(name))
            .map(|(_name, value)| value.as_str())
    }

    /// The whole body, refused past `limit` bytes.
    pub fn read_capped(mut self, limit: u64) -> Result<Vec<u8>, PlaceError> {
        self.body
            .read_capped(limit)
            .map_err(PlaceError::io("read response body"))?
            .ok_or(PlaceError::Remote(RemoteFault::ResponseTooLarge))
    }

    /// The body as a stream.
    pub fn into_reader(self) -> BodyReader {
        self.body
    }
}

/// Sends `request` to `endpoint` and reads the response's head. `timeout` bounds every read
/// and write on the connection.
pub fn send(
    endpoint: &Endpoint,
    request: Request<'_, '_>,
    timeout: Duration,
) -> Result<Response, PlaceError> {
    let is_head = request.method == "HEAD";
    let stream = connect(endpoint, timeout)?;
    let mut writer = stream.try_clone().map_err(PlaceError::io("clone socket"))?;
    write_request(&mut writer, endpoint, request).map_err(PlaceError::io("send request"))?;
    let mut reader = BufReader::new(stream);
    let (status, headers) = read_head(&mut reader)?;
    let framing = framing(status, &headers, is_head)?;
    Ok(Response {
        status,
        body: BodyReader::new(reader, framing),
        headers,
    })
}

fn connect(endpoint: &Endpoint, timeout: Duration) -> Result<TcpStream, PlaceError> {
    let address = (endpoint.host.as_str(), endpoint.port)
        .to_socket_addrs()
        .map_err(PlaceError::io("resolve host"))?
        .next()
        .ok_or(PlaceError::Remote(RemoteFault::BadEndpoint))?;
    let stream =
        TcpStream::connect_timeout(&address, timeout).map_err(PlaceError::io("connect"))?;
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(timeout)))
        .map_err(PlaceError::io("set timeouts"))?;
    Ok(stream)
}

fn write_request(
    writer: &mut TcpStream,
    endpoint: &Endpoint,
    request: Request<'_, '_>,
) -> io::Result<()> {
    let length = match &request.body {
        Body::Empty => 0,
        Body::Bytes(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        Body::Stream { length, .. } => *length,
    };
    let mut head = format!(
        "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n",
        request.method,
        request.target,
        endpoint.authority()
    );
    if length > 0 || request.method == "PUT" || request.method == "POST" {
        head.push_str(&format!("Content-Length: {length}\r\n"));
    }
    for (name, value) in request.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    let mut buffered = io::BufWriter::with_capacity(65_536, writer);
    buffered.write_all(head.as_bytes())?;
    match request.body {
        Body::Empty => {}
        Body::Bytes(bytes) => buffered.write_all(bytes)?,
        Body::Stream { reader, length } => {
            let copied = io::copy(&mut reader.take(length), &mut buffered)?;
            if copied != length {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "body short"));
            }
        }
    }
    buffered.flush()
}

type Head = (u16, Vec<(String, String)>);

fn read_head(reader: &mut BufReader<TcpStream>) -> Result<Head, PlaceError> {
    let malformed = || PlaceError::Remote(RemoteFault::MalformedResponse);
    let mut budget = HEAD_BYTES_MAX;
    let status_line = head_line(reader, &mut budget)?;
    let mut parts = status_line.split(' ');
    let version = parts.next().unwrap_or("");
    let status = parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .filter(|_code| version.starts_with("HTTP/1."))
        .ok_or_else(malformed)?;
    let mut headers = Vec::new();
    loop {
        let line = head_line(reader, &mut budget)?;
        if line.is_empty() {
            return Ok((status, headers));
        }
        if headers.len() >= HEADERS_MAX {
            return Err(PlaceError::Remote(RemoteFault::ResponseTooLarge));
        }
        let (name, value) = line.split_once(':').ok_or_else(malformed)?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
}

fn head_line(reader: &mut BufReader<TcpStream>, budget: &mut u64) -> Result<String, PlaceError> {
    let line = read_line(reader, *budget).map_err(|error| {
        if error.kind() == io::ErrorKind::InvalidData {
            PlaceError::Remote(RemoteFault::MalformedResponse)
        } else {
            PlaceError::Io {
                operation: "read response head",
                error,
            }
        }
    })?;
    let used = u64::try_from(line.len())
        .unwrap_or(u64::MAX)
        .saturating_add(2);
    *budget = budget.saturating_sub(used);
    Ok(line)
}

fn framing(status: u16, headers: &[(String, String)], head: bool) -> Result<Framing, PlaceError> {
    let find = |wanted: &str| {
        headers
            .iter()
            .find(|(name, _value)| name.eq_ignore_ascii_case(wanted))
            .map(|(_name, value)| value.as_str())
    };
    if head || status == 204 || status == 304 || (100..200).contains(&status) {
        return Ok(Framing::Empty);
    }
    if find("transfer-encoding").is_some_and(|value| value.eq_ignore_ascii_case("chunked")) {
        return Ok(Framing::Chunked);
    }
    match find("content-length") {
        Some(text) => text
            .parse::<u64>()
            .map(Framing::Length)
            .map_err(|_bad| PlaceError::Remote(RemoteFault::MalformedResponse)),
        None => Ok(Framing::UntilClose),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_are_read() {
        let endpoint = Endpoint::parse("http://127.0.0.1:9000/").unwrap();
        assert_eq!(endpoint.authority(), "127.0.0.1:9000");
        assert_eq!(endpoint.base(), "");
        let with_base = Endpoint::parse("http://store.invalid/a/b/").unwrap();
        assert_eq!(with_base.authority(), "store.invalid");
        assert_eq!(with_base.base(), "a/b");
    }

    // covers: REQ-S3-006
    #[test]
    fn bad_endpoints_are_refused() {
        assert!(matches!(
            Endpoint::parse("https://store.invalid"),
            Err(PlaceError::Remote(RemoteFault::SchemeNotSupported))
        ));
        assert!(Endpoint::parse("ftp://x").is_err());
        assert!(Endpoint::parse("http://:80").is_err());
        assert!(Endpoint::parse("http://h:99999").is_err());
    }
}
