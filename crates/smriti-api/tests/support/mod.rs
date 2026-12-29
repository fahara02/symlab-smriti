//! Shared by the API's tests: an invented archive of two folder places, a token file, the
//! server on a temporary socket, and a small HTTP client.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::too_many_arguments
)]

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use smriti_api::{ApiConfig, Listen, Listening, Server};
use smriti_core::{DomainId, PlaceId, SettingsDraft};
use smriti_engine::{EngineConfig, PlaceSpec};

/// The invented token.
pub const TOKEN: &str = "invented-token-0123456789abcdef0123456789";

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh, empty folder below the system's temporary folder, with a short name so that a
/// socket path inside it stays short.
pub fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "sa-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

/// The UUID of invented place `n`.
pub fn place(n: u8) -> PlaceId {
    let mut bytes = [0_u8; 16];
    bytes[0] = 0x70;
    bytes[15] = n;
    PlaceId(bytes)
}

/// An archive of two places on two devices at two sites, a token file, roots `in` and `out`.
pub fn config(work: &Path) -> ApiConfig {
    let spec = |n: u8| {
        let nodes = (
            DomainId(100 + u32::from(n)),
            DomainId(200 + u32::from(n)),
            DomainId(300 + u32::from(n)),
        );
        PlaceSpec::new(work.join(format!("place-{n}")), place(n), nodes)
    };
    let mut writer = [0_u8; 16];
    writer[0] = 0x77;
    let engine = EngineConfig {
        home: work.join("home"),
        settings: SettingsDraft::new(PlaceId(writer)),
        places: vec![spec(1), spec(2)],
    };
    fs::create_dir_all(&engine.home).unwrap();
    fs::create_dir_all(work.join("in")).unwrap();
    fs::create_dir_all(work.join("out")).unwrap();
    let mut config = ApiConfig::new(engine);
    config.token_file = work.join("api.token");
    write_token(&config.token_file);
    config.offer_roots = vec![work.join("in")];
    config.fetch_roots = vec![work.join("out")];
    config.listen = if cfg!(unix) {
        Listen::Unix(work.join("api.sock"))
    } else {
        Listen::Loopback(0)
    };
    config
}

fn write_token(path: &Path) {
    fs::write(path, format!("{TOKEN}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

/// Writes an invented file under the offer root and returns its path.
pub fn invented_file(work: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = work.join("in").join(name);
    fs::write(&path, bytes).unwrap();
    path
}

/// An answer: status, body, and whether it was a kept answer given again.
#[derive(Debug)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
    pub replay: bool,
}

/// A client of one server.
pub struct Client {
    pub listening: Listening,
    pub token: String,
}

impl Client {
    pub fn new(server: &Server) -> Client {
        Client {
            listening: server.listening().clone(),
            token: TOKEN.to_owned(),
        }
    }

    /// Sends one request and reads the whole answer.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<&Value>,
    ) -> Answer {
        let body = body.map(Value::to_string).unwrap_or_default();
        let mut head = format!(
            "{method} {path} HTTP/1.1\r\nHost: smriti\r\n\
             Authorization: Bearer {}\r\nContent-Length: {}\r\n",
            self.token,
            body.len()
        );
        if let Some(key) = key {
            head.push_str(&format!("Idempotency-Key: {key}\r\n"));
        }
        head.push_str("\r\n");
        head.push_str(&body);
        let raw = self.exchange(head.as_bytes());
        parse_answer(&raw)
    }

    fn exchange(&self, request: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        match &self.listening {
            Listening::Loopback(address) => {
                let mut stream = TcpStream::connect(address).unwrap();
                stream.write_all(request).unwrap();
                stream.read_to_end(&mut raw).unwrap();
            }
            #[cfg(unix)]
            Listening::Unix(path) => {
                let mut stream = std::os::unix::net::UnixStream::connect(path).unwrap();
                stream.write_all(request).unwrap();
                stream.read_to_end(&mut raw).unwrap();
            }
            #[cfg(not(unix))]
            Listening::Unix(_) => panic!("no unix sockets here"),
        }
        raw
    }

    /// Uploads bytes to `POST /v1/offer/upload` with these extra headers.
    pub fn upload(&self, bytes: &[u8], key: &str, headers: &[(&str, &str)]) -> Answer {
        let mut head = format!(
            "POST /v1/offer/upload HTTP/1.1\r\nHost: smriti\r\n\
             Authorization: Bearer {}\r\nContent-Length: {}\r\nIdempotency-Key: {key}\r\n",
            self.token,
            bytes.len()
        );
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        head.push_str("\r\n");
        let mut request = head.into_bytes();
        request.extend_from_slice(bytes);
        parse_answer(&self.exchange(&request))
    }

    pub fn get(&self, path: &str) -> Answer {
        self.send("GET", path, None, None)
    }

    pub fn post(&self, path: &str, key: &str, body: Value) -> Answer {
        self.send("POST", path, Some(key), Some(&body))
    }

    /// Offers an invented file and returns the answer.
    pub fn offer(&self, path: &Path, key: &str) -> Answer {
        self.post(
            "/v1/offer",
            key,
            json!({ "path": path.display().to_string(), "person": "tester" }),
        )
    }

    /// Every event after `after`, without waiting.
    pub fn events(&self, after: u64) -> Answer {
        self.get(&format!("/v1/events?after={after}&wait_ms=0"))
    }

    /// Polls a job until it is final, for at most a minute.
    pub fn final_job(&self, job: u64) -> Value {
        let start = Instant::now();
        loop {
            let answer = self.get(&format!("/v1/jobs/{job}"));
            assert_eq!(answer.status, 200, "{:?}", answer.body);
            let state = answer.body["state"].as_str().unwrap().to_owned();
            if !["queued", "running"].contains(&state.as_str()) {
                return answer.body;
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "job {job} did not end"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn parse_answer(raw: &[u8]) -> Answer {
    let text = String::from_utf8_lossy(raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP answer");
    let status: u16 = head.split(' ').nth(1).unwrap().parse().unwrap();
    let replay = head
        .lines()
        .any(|line| line.eq_ignore_ascii_case("Idempotent-Replay: true"));
    let body = serde_json::from_str(body).unwrap_or(Value::Null);
    Answer {
        status,
        body,
        replay,
    }
}

/// The error code of an error answer.
pub fn code(answer: &Answer) -> &str {
    answer.body["error"]["code"].as_str().unwrap_or("")
}
