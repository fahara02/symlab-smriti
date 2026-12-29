//! A small, strict HTTP/1.1 reader and writer: one request per connection, a body only with
//! `Content-Length`, bounded head and body. Enough for the control API and no more.

use std::io::{self, BufRead, Read, Write};

use crate::error::{ApiError, Code};

/// The most bytes of request line and headers.
const HEAD_BYTES_MAX: u64 = 16_384;
/// The most bytes of a body.
pub const BODY_BYTES_MAX: u64 = 1_048_576;

/// One request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// `GET`, `POST`, ...
    pub method: String,
    /// The path, without the query.
    pub path: String,
    /// The query's pairs, in order.
    pub query: Vec<(String, String)>,
    /// The headers, names in lowercase.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

impl Request {
    /// The first header named `name` (lowercase).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The first query value named `name`.
    pub fn query(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// One answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// The status.
    pub status: u16,
    /// The JSON body.
    pub body: String,
    /// True for a kept answer given again.
    pub replay: bool,
}

/// Reads one request; `Ok(None)` when the peer closed before sending anything.
pub fn read_request(reader: &mut dyn BufRead) -> Result<Option<Request>, ApiError> {
    let mut budget = HEAD_BYTES_MAX;
    let Some(line) = read_line(reader, &mut budget)? else {
        return Ok(None);
    };
    let mut request = request_line(&line)?;
    loop {
        let header = read_line(reader, &mut budget)?.unwrap_or_default();
        if header.is_empty() {
            break;
        }
        let (name, value) = header
            .split_once(':')
            .ok_or_else(|| malformed("a header without a colon"))?;
        let pair = (name.trim().to_ascii_lowercase(), value.trim().to_owned());
        request.headers.push(pair);
    }
    request.body = read_body(reader, &request)?;
    Ok(Some(request))
}

/// The method, path and query of a request line.
fn request_line(line: &str) -> Result<Request, ApiError> {
    let mut parts = line.split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(malformed(
            "a request line needs a method, a path and a version",
        ));
    };
    if !version.starts_with("HTTP/1.") || parts.next().is_some() {
        return Err(malformed("only HTTP/1.x is spoken"));
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (key.to_owned(), value.to_owned())
        })
        .collect();
    Ok(Request {
        method: method.to_owned(),
        path: path.to_owned(),
        query,
        headers: Vec::new(),
        body: Vec::new(),
    })
}

/// One line without its end, within the budget; none at the end of the stream.
fn read_line(reader: &mut dyn BufRead, budget: &mut u64) -> Result<Option<String>, ApiError> {
    let mut line = String::new();
    let count = reader
        .take(*budget)
        .read_line(&mut line)
        .map_err(|error| malformed_io(&error))?;
    if count == 0 {
        return Ok(None);
    }
    let used = u64::try_from(count).unwrap_or(u64::MAX);
    *budget = budget.saturating_sub(used);
    if !line.ends_with('\n') {
        let error = ApiError::new(Code::BadRequest, "the request head is too long");
        return Err(error);
    }
    Ok(Some(line.trim_end_matches(['\r', '\n']).to_owned()))
}

/// The body that `Content-Length` announces.
fn read_body(reader: &mut dyn BufRead, request: &Request) -> Result<Vec<u8>, ApiError> {
    if request.header("transfer-encoding").is_some() {
        return Err(malformed("send the body with Content-Length"));
    }
    let Some(length) = request.header("content-length") else {
        return Ok(Vec::new());
    };
    let length: u64 = length
        .parse()
        .map_err(|_| malformed("Content-Length is not a number"))?;
    let most = if request.path == crate::upload::UPLOAD_PATH {
        crate::upload::UPLOAD_BYTES_MAX
    } else {
        BODY_BYTES_MAX
    };
    if length > most {
        return Err(ApiError::new(
            Code::BodyTooLarge,
            "the body is over its limit (1 MiB; an upload 64 MiB)",
        ));
    }
    let mut body = Vec::new();
    let _read = reader
        .take(length)
        .read_to_end(&mut body)
        .map_err(|error| malformed_io(&error))?;
    if u64::try_from(body.len()).ok() != Some(length) {
        return Err(malformed("the body is shorter than Content-Length"));
    }
    Ok(body)
}

/// Writes an answer and closes the exchange.
pub fn write_response(writer: &mut dyn Write, response: &Response) -> io::Result<()> {
    let replay = if response.replay {
        "Idempotent-Replay: true\r\n"
    } else {
        ""
    };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n{replay}\r\n",
        response.status,
        reason(response.status),
        response.body.len()
    );
    writer.write_all(head.as_bytes())?;
    writer.write_all(response.body.as_bytes())?;
    writer.flush()
}

/// The reason phrase of a status.
fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        413 => "Content Too Large",
        422 => "Unprocessable Content",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        503 => "Service Unavailable",
        _ => "Unknown",
    }
}

fn malformed(message: &str) -> ApiError {
    ApiError::new(Code::BadRequest, message)
}

fn malformed_io(error: &io::Error) -> ApiError {
    ApiError::new(
        Code::BadRequest,
        format!("the request could not be read: {error}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-API-001
    #[test]
    fn a_request_is_read_with_its_query_headers_and_body() {
        let text = "POST /v1/offer?a=1&b=two HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\
                    Idempotency-Key: k1\r\n\r\n{}";
        let mut reader = io::BufReader::new(text.as_bytes());
        let request = read_request(&mut reader).unwrap().unwrap();
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/v1/offer");
        assert_eq!(request.query("b"), Some("two"));
        assert_eq!(request.header("idempotency-key"), Some("k1"));
        assert_eq!(request.body, b"{}");
        let chunked = "POST /v1/offer HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
        let mut reader = io::BufReader::new(chunked.as_bytes());
        assert!(read_request(&mut reader).is_err());
        let big = format!(
            "POST / HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
            BODY_BYTES_MAX + 1
        );
        let mut reader = io::BufReader::new(big.as_bytes());
        let error = read_request(&mut reader).unwrap_err();
        assert_eq!(error.code, Code::BodyTooLarge);
    }
}
