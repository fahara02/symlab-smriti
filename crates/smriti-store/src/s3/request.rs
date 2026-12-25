//! Signed requests to an S3-compatible store, path-style (`/bucket/key`), and the store's error
//! answers read into typed faults.

use std::sync::Arc;
use std::time::Duration;

use crate::digest::sha256_bytes;
use crate::error::{PlaceError, RemoteFault, StoreCode};
use crate::ids::to_hex;
use crate::remote::http::{self, Body, Endpoint, Request, Response};
use crate::remote::sigv4::{self, Credentials, EMPTY_PAYLOAD_SHA256, Signing};
use crate::remote::wall::{WallClock, amz_date};
use crate::remote::xml;

/// The longest error or listing body read, in bytes.
pub const SMALL_BODY_MAX: u64 = 4_194_304;

/// How to reach one bucket.
#[derive(Clone)]
pub struct Client {
    /// Where the store is.
    pub endpoint: Endpoint,
    /// The region signed for.
    pub region: String,
    /// The bucket.
    pub bucket: String,
    /// The keys to sign with.
    pub credentials: Credentials,
    /// The clock requests are dated by.
    pub wall: Arc<dyn WallClock>,
    /// The bound on every read and write of a connection.
    pub timeout: Duration,
}

/// One request: an object name inside the bucket (or none, for the bucket itself), a query,
/// extra headers, and a body with its SHA-256.
pub struct Call<'a> {
    /// `GET`, `PUT`, `HEAD`, `DELETE`.
    pub method: &'a str,
    /// The object's full name inside the bucket, not encoded; `None` for the bucket.
    pub object: Option<&'a str>,
    /// Query pairs, not encoded.
    pub query: &'a [(&'a str, &'a str)],
    /// Extra headers, names in lowercase.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Body<'a>,
    /// The body's SHA-256 in hexadecimal.
    pub payload_sha256: String,
}

impl<'a> Call<'a> {
    /// A call without a body.
    pub fn bare(method: &'a str, object: Option<&'a str>, query: &'a [(&'a str, &'a str)]) -> Self {
        Call {
            method,
            object,
            query,
            headers: Vec::new(),
            body: Body::Empty,
            payload_sha256: EMPTY_PAYLOAD_SHA256.to_owned(),
        }
    }

    /// A call with a small body held in memory.
    pub fn with_bytes(
        method: &'a str,
        object: Option<&'a str>,
        query: &'a [(&'a str, &'a str)],
        bytes: &'a [u8],
    ) -> Self {
        Call {
            method,
            object,
            query,
            headers: Vec::new(),
            body: Body::Bytes(bytes),
            payload_sha256: to_hex(&sha256_bytes(bytes)),
        }
    }
}

impl Client {
    /// Signs and sends `call`.
    pub fn call(&self, call: Call<'_>) -> Result<Response, PlaceError> {
        let path = self.path(call.object);
        let query = sigv4::canonical_query(call.query);
        let date = amz_date(self.wall.unix_seconds());
        let mut headers = call.headers;
        headers.push((
            "x-amz-content-sha256".to_owned(),
            call.payload_sha256.clone(),
        ));
        headers.push(("x-amz-date".to_owned(), date.clone()));
        let mut signed = headers.clone();
        signed.push(("host".to_owned(), self.endpoint.authority()));
        let signing = Signing {
            method: call.method,
            path: &path,
            query: &query,
            headers: &signed,
            payload_sha256: &call.payload_sha256,
            amz_date: &date,
            region: &self.region,
            service: "s3",
        };
        let authorization = sigv4::authorization(&self.credentials, &signing);
        headers.push(("authorization".to_owned(), authorization));
        let target = if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        };
        let request = Request {
            method: call.method,
            target: &target,
            headers: &headers,
            body: call.body,
        };
        http::send(&self.endpoint, request, self.timeout)
    }

    /// `/[base/]bucket[/object]`, encoded.
    fn path(&self, object: Option<&str>) -> String {
        let mut path = String::from("/");
        if !self.endpoint.base().is_empty() {
            path.push_str(&sigv4::uri_encode(self.endpoint.base(), true));
            path.push('/');
        }
        path.push_str(&sigv4::uri_encode(&self.bucket, false));
        if let Some(name) = object {
            path.push('/');
            path.push_str(&sigv4::uri_encode(name, true));
        }
        path
    }
}

/// The typed fault for a response that is not a success.
pub fn status_error(response: Response) -> PlaceError {
    let status = response.status;
    let code = response
        .read_capped(SMALL_BODY_MAX)
        .ok()
        .and_then(|body| String::from_utf8(body).ok())
        .and_then(|text| xml::first(&text, "Code"))
        .map_or(StoreCode::Other, |name| StoreCode::from_name(&name));
    PlaceError::Remote(RemoteFault::Status { status, code })
}

/// The body of a successful response as text, or the typed fault.
pub fn success_text(response: Response) -> Result<String, PlaceError> {
    if !(200..300).contains(&response.status) {
        return Err(status_error(response));
    }
    let body = response.read_capped(SMALL_BODY_MAX)?;
    String::from_utf8(body).map_err(|_bad| PlaceError::Remote(RemoteFault::MalformedResponse))
}

/// Succeeds on a 2xx answer, discarding its body.
pub fn success(response: Response) -> Result<(), PlaceError> {
    success_text(response).map(|_text| ())
}

/// The base64 MD5 of `bytes`, for `Content-MD5`, which object-lock requests must carry.
pub fn content_md5(bytes: &[u8]) -> String {
    use md5::Digest;
    let digest = md5::Md5::digest(bytes);
    crate::remote::base64::encode(digest.as_slice())
}
