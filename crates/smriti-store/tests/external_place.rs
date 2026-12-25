#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity
)]
//! The read-only external place against a tiny HTTP server run inside the test: reads, checks
//! by digest header and by full hash, the listing, and every write refused by type while the
//! server sees nothing but `GET` and `HEAD`.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::ops::ControlFlow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use smriti_store::{
    CheckMode, CheckedBy, CloneRefusal, DigestHeader, ExternalCheck, ExternalConfig,
    ExternalLimits, ExternalPlace, Key, Place, PlaceError, PlaceId, Prefix, Refusal, sha256_bytes,
    to_hex,
};

/// What the server holds: path → (body, extra header line).
type Files = BTreeMap<String, (Vec<u8>, String)>;

/// Starts a server on a free local port; returns its base address and the methods it saw.
fn serve(files: Files) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let _server = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let stream = stream.unwrap();
            answer(stream, &files, &log);
        }
    });
    (base, seen)
}

fn answer(mut stream: std::net::TcpStream, files: &Files, log: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    let _count = reader.read_line(&mut line).unwrap();
    loop {
        let mut header = String::new();
        let _count = reader.read_line(&mut header).unwrap();
        if header.trim().is_empty() {
            break;
        }
    }
    let mut parts = line.split(' ');
    let method = parts.next().unwrap().to_owned();
    let path = parts.next().unwrap().to_owned();
    log.lock().unwrap().push(format!("{method} {path}"));
    let reply = match files.get(&path) {
        Some((body, extra)) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
                body.len()
            );
            let mut reply = head.into_bytes();
            if method == "GET" {
                reply.extend_from_slice(body);
            }
            reply
        }
        None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
    };
    stream.write_all(&reply).unwrap();
}

fn files() -> Files {
    let good = b"kept elsewhere by someone else".to_vec();
    let hex = to_hex(&sha256_bytes(&good));
    let mut files = Files::new();
    let _old = files.insert(
        "/store/a/1".into(),
        (good.clone(), format!("x-sha256: {hex}\r\n")),
    );
    let repr = format!(
        "Repr-Digest: sha-256=:{}:\r\n",
        smriti_store::remote::base64::encode(&sha256_bytes(&good))
    );
    let _old = files.insert("/store/a/2".into(), (good.clone(), repr));
    let _old = files.insert(
        "/store/a/3".into(),
        (b"other bytes".to_vec(), format!("x-sha256: {hex}\r\n")),
    );
    let _old = files.insert("/store/b".into(), (good, String::new()));
    let listing = "a/2 30\nb 30\na/1 30\na-z 1\na/3 11\n".as_bytes().to_vec();
    let _old = files.insert("/store/index.txt".into(), (listing, String::new()));
    files
}

fn place(base: &str, digest: DigestHeader, listing: bool) -> ExternalPlace {
    let config = ExternalConfig {
        id: PlaceId([0xe0; 16]),
        base: format!("{base}/store"),
        template: "{base}/{key}".to_owned(),
        listing: listing.then(|| "{base}/index.txt".to_owned()),
        digest,
        domain: "site-far/service".to_owned(),
    };
    let limits = ExternalLimits {
        timeout: Duration::from_secs(10),
        ..ExternalLimits::default()
    };
    ExternalPlace::new(config, limits).unwrap()
}

fn key(text: &str) -> Key {
    Key::new(text).unwrap()
}

// covers: REQ-EXT-001
#[test]
fn every_write_hold_and_removal_is_refused_and_never_sent() {
    let (base, seen) = serve(files());
    let place = place(&base, DigestHeader::None, false);
    let refused = |result: Result<(), PlaceError>| {
        assert!(
            matches!(result, Err(PlaceError::Refused(Refusal::ReadOnly))),
            "{result:?}"
        );
    };
    refused(place.put_new(&key("new"), &mut &b"x"[..]).map(|_r| ()));
    refused(place.hold(&key("a/1"), Duration::from_secs(1)).map(|_t| ()));
    refused(
        place
            .remove(&key("a/1"), place.now().plus(Duration::from_secs(9)))
            .map(|_r| ()),
    );
    let clone = place.clone_to(&key("a/1"), std::path::Path::new("/nonexistent/x"));
    assert!(matches!(
        clone,
        Err(PlaceError::CloneRefused {
            reason: CloneRefusal::NotByThisPlace,
            ..
        })
    ));
    assert_eq!(place.domain(), "site-far/service");
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent");
}

// covers: REQ-EXT-002
#[test]
fn objects_are_read_and_sized_through_the_template() {
    let (base, seen) = serve(files());
    let place = place(&base, DigestHeader::None, false);
    let mut bytes = Vec::new();
    let _count = place
        .get(&key("a/1"))
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    assert_eq!(bytes, b"kept elsewhere by someone else");
    assert_eq!(place.head(&key("a/1")).unwrap().size, 30);
    assert!(matches!(
        place.get(&key("a/9")),
        Err(PlaceError::NotFound(_))
    ));
    assert!(matches!(
        place.head(&key("a/9")),
        Err(PlaceError::NotFound(_))
    ));
    for request in seen.lock().unwrap().iter() {
        assert!(
            request.starts_with("GET ") || request.starts_with("HEAD "),
            "{request}"
        );
    }
}

// covers: REQ-EXT-003
#[test]
fn checks_use_the_digest_header_or_hash_the_whole_object() {
    let (base, _seen) = serve(files());
    let expected = sha256_bytes(b"kept elsewhere by someone else");
    let hex = place(&base, DigestHeader::HexSha256("x-sha256".to_owned()), false);
    let by_header = |key_text: &str| hex.check(&key(key_text), &expected, CheckMode::DigestHeader);
    assert_eq!(
        by_header("a/1").unwrap(),
        ExternalCheck::Matches(CheckedBy::DigestHeader)
    );
    // The header claims the right digest for other bytes: only a full check finds it.
    assert_eq!(
        by_header("a/3").unwrap(),
        ExternalCheck::Matches(CheckedBy::DigestHeader)
    );
    let full = hex
        .check(&key("a/3"), &expected, CheckMode::FullGet)
        .unwrap();
    assert_eq!(full, ExternalCheck::Differs(CheckedBy::FullHash));
    assert_eq!(by_header("b").unwrap(), ExternalCheck::NoDigestHeader);
    assert_eq!(by_header("a/9").unwrap(), ExternalCheck::Missing);
    let full = hex
        .check(&key("a/9"), &expected, CheckMode::FullGet)
        .unwrap();
    assert_eq!(full, ExternalCheck::Missing);
    let repr = place(&base, DigestHeader::ReprDigest, false);
    let checked = repr
        .check(&key("a/2"), &expected, CheckMode::DigestHeader)
        .unwrap();
    assert_eq!(checked, ExternalCheck::Matches(CheckedBy::DigestHeader));
    let other = sha256_bytes(b"something else");
    let checked = repr
        .check(&key("a/2"), &other, CheckMode::DigestHeader)
        .unwrap();
    assert_eq!(checked, ExternalCheck::Differs(CheckedBy::DigestHeader));
}

// covers: REQ-EXT-004
#[test]
fn the_listing_is_in_component_order_or_refused_when_not_offered() {
    let (base, _seen) = serve(files());
    let listed = place(&base, DigestHeader::None, true);
    let mut seen = Vec::new();
    let end = listed
        .list(&Prefix::root(), &mut |entry| {
            seen.push(format!("{}:{}", entry.key, entry.size));
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(seen, ["a/1:30", "a/2:30", "a/3:11", "a-z:1", "b:30"]);
    assert_eq!(end, smriti_store::ListEnd::Complete { count: 5 });
    let mut under_a = 0;
    let _end = listed
        .list(&Prefix::new("a").unwrap(), &mut |_entry| {
            under_a += 1;
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(under_a, 3);
    let unlisted = place(&base, DigestHeader::None, false);
    let refused = unlisted.list(&Prefix::root(), &mut |_entry| ControlFlow::Continue(()));
    assert!(matches!(
        refused,
        Err(PlaceError::Refused(Refusal::NotOffered))
    ));
}
