//! AWS Signature Version 4 for S3-compatible stores, written here with `hmac` and `sha2` so no
//! SDK is needed. Every header a request sends is signed. The payload is signed by its SHA-256,
//! computed before the request is sent.

use std::fmt;

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use crate::digest::sha256_bytes;
use crate::ids::to_hex;

/// The SHA-256 of an empty payload, in hexadecimal.
pub const EMPTY_PAYLOAD_SHA256: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
/// The signing algorithm's name.
const ALGORITHM: &str = "AWS4-HMAC-SHA256";

/// An access key and its secret. The secret is never printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    /// The access key id.
    pub access_key: String,
    /// The secret access key.
    pub secret_key: String,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Credentials({}, secret hidden)", self.access_key)
    }
}

/// What one request is signed over.
#[derive(Clone, Copy, Debug)]
pub struct Signing<'a> {
    /// `GET`, `PUT`, `HEAD`, `DELETE`.
    pub method: &'a str,
    /// The path, already percent-encoded.
    pub path: &'a str,
    /// The canonical query string (see [`canonical_query`]).
    pub query: &'a str,
    /// Every header sent, `host` included, names in lowercase.
    pub headers: &'a [(String, String)],
    /// The payload's SHA-256 in hexadecimal.
    pub payload_sha256: &'a str,
    /// `YYYYMMDDTHHMMSSZ`.
    pub amz_date: &'a str,
    /// The region, for example `us-east-1`.
    pub region: &'a str,
    /// The service, `s3`.
    pub service: &'a str,
}

/// The `Authorization` header's value for `signing` with `credentials`.
pub fn authorization(credentials: &Credentials, signing: &Signing<'_>) -> String {
    let mut headers: Vec<(String, String)> = signing
        .headers
        .iter()
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    headers.sort();
    let signed_headers = headers
        .iter()
        .map(|(name, _value)| name.as_str())
        .collect::<Vec<&str>>()
        .join(";");
    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let canonical_request = format!(
        "{}\n{}\n{}\n{canonical_headers}\n{signed_headers}\n{}",
        signing.method, signing.path, signing.query, signing.payload_sha256
    );
    let day = signing.amz_date.get(..8).unwrap_or("");
    let scope = format!("{day}/{}/{}/aws4_request", signing.region, signing.service);
    let to_sign = format!(
        "{ALGORITHM}\n{}\n{scope}\n{}",
        signing.amz_date,
        to_hex(&sha256_bytes(canonical_request.as_bytes()))
    );
    let key = signing_key(
        &credentials.secret_key,
        day,
        signing.region,
        signing.service,
    );
    let signature = to_hex(&hmac(&key, to_sign.as_bytes()));
    format!(
        "{ALGORITHM} Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key
    )
}

/// The key derived from the secret for one day, region and service.
fn signing_key(secret: &str, day: &str, region: &str, service: &str) -> Vec<u8> {
    let start = format!("AWS4{secret}");
    let dated = hmac(start.as_bytes(), day.as_bytes());
    let regional = hmac(&dated, region.as_bytes());
    let serviced = hmac(&regional, service.as_bytes());
    hmac(&serviced, b"aws4_request")
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    // HMAC takes a key of any length, so this never fails; an empty result would only make
    // the store refuse the signature.
    match <Hmac<Sha256> as KeyInit>::new_from_slice(key) {
        Ok(mut mac) => {
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        Err(_invalid) => Vec::new(),
    }
}

/// Percent-encodes `text` as SigV4 asks: everything but `A-Z a-z 0-9 - . _ ~` (and `/` when
/// `keep_slash`, for paths).
pub fn uri_encode(text: &str, keep_slash: bool) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        let plain = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if plain || (keep_slash && byte == b'/') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The canonical query string: names and values encoded, sorted by name then value, joined by
/// `&`; a name without a value keeps its `=`.
pub fn canonical_query(pairs: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = pairs
        .iter()
        .map(|(name, value)| (uri_encode(name, false), uri_encode(value, false)))
        .collect();
    encoded.sort();
    encoded
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<String>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-S3-006
    /// The "GET Object" example of the S3 SigV4 documentation.
    #[test]
    fn the_documented_get_object_example() {
        let credentials = Credentials {
            access_key: "AKIAIOSFODNN7EXAMPLE".to_owned(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_owned(),
        };
        let headers = vec![
            (
                "host".to_owned(),
                "examplebucket.s3.amazonaws.com".to_owned(),
            ),
            ("range".to_owned(), "bytes=0-9".to_owned()),
            (
                "x-amz-content-sha256".to_owned(),
                EMPTY_PAYLOAD_SHA256.to_owned(),
            ),
            ("x-amz-date".to_owned(), "20130524T000000Z".to_owned()),
        ];
        let signing = Signing {
            method: "GET",
            path: "/test.txt",
            query: "",
            headers: &headers,
            payload_sha256: EMPTY_PAYLOAD_SHA256,
            amz_date: "20130524T000000Z",
            region: "us-east-1",
            service: "s3",
        };
        let header = authorization(&credentials, &signing);
        assert!(header.ends_with(
            "Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        ));
        assert!(header.contains("SignedHeaders=host;range;x-amz-content-sha256;x-amz-date"));
    }

    #[test]
    fn encoding_and_query_order() {
        assert_eq!(uri_encode("a/b=c+d e", true), "a/b%3Dc%2Bd%20e");
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
        let query = canonical_query(&[("prefix", "x/"), ("list-type", "2"), ("delimiter", "/")]);
        assert_eq!(query, "delimiter=%2F&list-type=2&prefix=x%2F");
        assert_eq!(canonical_query(&[("versioning", "")]), "versioning=");
    }
}
