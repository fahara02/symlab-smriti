//! The acceptance suite's harness: a work folder with three places, the `smriti` program run
//! as the daemon that serves the control API, a client over its unix socket, a hard kill and
//! a restart, invented files, and the copy of an object found on a place by its bytes.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

static NEXT: AtomicU32 = AtomicU32::new(0);

/// The token every request carries.
const TOKEN: &str = "acceptance-token-of-forty-printable-chars";

/// A deterministic stream of numbers, so a failing run can be repeated with its seed.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed ^ 0x9e37_79b9_7f4a_7c15)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// One work folder: the configuration, three places (two devices at one site, one at
/// another), the offer and fetch roots, and the daemon when it runs.
pub struct Work {
    pub root: PathBuf,
    pub config: PathBuf,
    daemon: Option<Child>,
}

impl Work {
    pub fn new(label: &str, copies_target: u64) -> Work {
        Work::made(label, copies_target, false)
    }

    /// Three folder places and a removable volume `vault` at a site of its own.
    pub fn with_volume(label: &str, copies_target: u64) -> Work {
        Work::made(label, copies_target, true)
    }

    fn made(label: &str, copies_target: u64, volume: bool) -> Work {
        let base =
            std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let root = base.join(format!(
            "smriti-accept-{label}-{}-{stamp}-{n}",
            std::process::id()
        ));
        fs::create_dir_all(root.join("in")).unwrap();
        fs::create_dir_all(root.join("out")).unwrap();
        fs::write(root.join("api.token"), format!("{TOKEN}\n")).unwrap();
        fs::set_permissions(root.join("api.token"), fs::Permissions::from_mode(0o600)).unwrap();
        let mut text = format!(
            "home = \"home\"\nwriter = \"77000000-0000-4000-8000-000000000001\"\n\n\
             [settings]\ncopies_target = {copies_target}\nscan_idle_ms = 1000\n\n\
             [api]\nsocket = \"api.sock\"\ntoken_file = \"api.token\"\n\
             offer_roots = [\"in\"]\nfetch_roots = [\"out\"]\n"
        );
        for (n, (name, site, device)) in [
            ("one", "north", "disk-a"),
            ("two", "north", "disk-b"),
            ("three", "south", "disk-c"),
        ]
        .iter()
        .enumerate()
        {
            text.push_str(&format!(
                "\n[[place]]\nname = \"{name}\"\nroot = \"places/{name}\"\n\
                 id = \"{}\"\nsite = \"{site}\"\ndevice = \"{device}\"\nvolume = \"{device}-1\"\n",
                place_id(n)
            ));
        }
        if volume {
            text = text.replacen(
                "\n[settings]",
                "archive = \"7a000000-0000-4000-8000-000000000001\"\n\n[settings]",
                1,
            );
            text.push_str(&format!(
                "\n[[place]]\nname = \"vault\"\nroot = \"volumes/vault\"\nid = \"{}\"\n\
                 site = \"vault\"\ndevice = \"disk-v\"\nvolume = \"disk-v-1\"\nremovable = true\n",
                place_id(3)
            ));
            fs::create_dir_all(root.join("volumes").join("vault")).unwrap();
        }
        let config = root.join("smriti.toml");
        fs::write(&config, text).unwrap();
        Work {
            root,
            config,
            daemon: None,
        }
    }

    /// Runs `smriti --config <config> <arguments>` while the daemon is stopped.
    pub fn smriti(&self, arguments: &[&str]) -> Output {
        assert!(self.daemon.is_none(), "the daemon holds the home");
        let output = Command::new(env!("CARGO_BIN_EXE_smriti"))
            .arg("--config")
            .arg(&self.config)
            .args(arguments)
            .output()
            .unwrap();
        eprintln!(
            "$ smriti {}\n{}{}(exit {:?})",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            output.status.code()
        );
        output
    }

    /// Starts the daemon and waits until its socket answers.
    pub fn start(&mut self) {
        assert!(self.daemon.is_none());
        let socket = self.root.join("api.sock");
        let mut child = Command::new(env!("CARGO_BIN_EXE_smriti"))
            .arg("--config")
            .arg(&self.config)
            .arg("run")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        assert!(
            first.starts_with("smriti serving the control API"),
            "{first}"
        );
        self.daemon = Some(child);
        let started = Instant::now();
        while self.try_call("GET", "/v1/status", None).is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the API never answered at {}",
                socket.display()
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Kills the daemon with SIGKILL: no clean close, no index written.
    pub fn kill_hard(&mut self) {
        let mut child = self.daemon.take().expect("running");
        child.kill().unwrap();
        let _status = child.wait().unwrap();
    }

    /// Stops the daemon with SIGTERM and waits for its clean close.
    pub fn stop(&mut self) {
        let mut child = self.daemon.take().expect("running");
        let signal = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(signal.success());
        let started = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success(), "{status:?}");
                return;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "the daemon did not stop"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// One request; none when the daemon cannot be reached (killed, or not ready). `send` is
    /// a POST's idempotency key (empty: none) and body.
    pub fn try_call(
        &self,
        method: &str,
        path: &str,
        send: Option<(&str, &Value)>,
    ) -> Option<(u16, Value)> {
        call_at(&self.root.join("api.sock"), method, path, send)
    }

    /// One request that must be answered.
    pub fn call(&self, method: &str, path: &str, send: Option<(&str, &Value)>) -> (u16, Value) {
        self.try_call(method, path, send)
            .expect("the daemon answers")
    }

    /// Writes an invented file under the offer root.
    pub fn invented(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join("in").join(name);
        fs::write(&path, bytes).unwrap();
        path
    }

    /// The record of `object`, as the API answers it.
    pub fn record(&self, object: &str) -> Value {
        let query = json!({ "objects": [object] });
        let (status, body) = self.call("POST", "/v1/query", Some(("", &query)));
        assert_eq!(status, 200, "{body}");
        body["records"][0].clone()
    }

    /// The file on place `name` holding exactly `bytes`, if any.
    pub fn copy_on(&self, name: &str, bytes: &[u8]) -> Option<PathBuf> {
        files_below(&self.root.join("places").join(name))
            .into_iter()
            .find(|path| {
                fs::metadata(path).is_ok_and(|meta| meta.len() == bytes.len() as u64)
                    && fs::read(path).is_ok_and(|read| read == bytes)
            })
    }

    /// How many files on place `name` hold exactly `bytes`.
    pub fn copies_on(&self, name: &str, bytes: &[u8]) -> usize {
        files_below(&self.root.join("places").join(name))
            .iter()
            .filter(|path| fs::read(path).is_ok_and(|read| read == bytes))
            .count()
    }

    /// Every file on the places and the volume, with its size and modification time.
    pub fn file_list(&self) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        let mut files = files_below(&self.root.join("places"));
        files.extend(files_below(&self.root.join("volumes")));
        files
            .into_iter()
            .filter_map(|path| {
                let meta = fs::metadata(&path).ok()?;
                Some((path, meta.len(), meta.modified().ok()?))
            })
            .collect()
    }

    /// True when the volume holds a file with exactly `bytes`.
    pub fn copy_on_volume(&self, bytes: &[u8]) -> bool {
        files_below(&self.root.join("volumes").join("vault"))
            .iter()
            .any(|path| fs::read(path).is_ok_and(|read| read == bytes))
    }

    /// The API's socket.
    pub fn socket(&self) -> PathBuf {
        self.root.join("api.sock")
    }

    /// Waits until `object` has `copies` valid copies, for at most `seconds`.
    pub fn wait_copies(&self, object: &str, copies: u64, seconds: u64) -> Value {
        let started = Instant::now();
        loop {
            let record = self.record(object);
            if record["valid_copies"].as_u64() >= Some(copies) {
                return record;
            }
            assert!(
                started.elapsed() < Duration::from_secs(seconds),
                "{object}: {record}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Offers the file at `path`; the object id when a receipt came: the archive's outcome
    /// `accepted` or `already_accepted`, never a mere answer (`not_accepted` is answered too).
    pub fn offer(&self, path: &Path, key: &str) -> Option<String> {
        let body = json!({ "path": path.display().to_string() });
        let (status, answer) = self.try_call("POST", "/v1/offer", Some((key, &body)))?;
        let receipt = status == 200
            && matches!(
                answer["outcome"].as_str(),
                Some("accepted" | "already_accepted")
            );
        receipt
            .then(|| answer["object"].as_str().map(str::to_owned))
            .flatten()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Some(mut child) = self.daemon.take() {
            let _killed = child.kill();
            let _waited = child.wait();
        }
        if !std::thread::panicking() {
            let _removed = fs::remove_dir_all(&self.root);
        }
    }
}

/// The id of place `n` of the work folder.
pub fn place_id(n: usize) -> String {
    format!("70000000-0000-4000-8000-0000000000{n:02}")
}

/// Invented bytes for object `n`, `size` long, distinct for every `n`.
pub fn invented_bytes(n: u64, size: usize) -> Vec<u8> {
    let mut rng = Rng::new(n.wrapping_mul(0x0100_0000_01b3).wrapping_add(7));
    let mut bytes: Vec<u8> = (0..size)
        .map(|_| u8::try_from(rng.below(256)).unwrap())
        .collect();
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes
}

/// One request to the API at `socket`; none when it cannot be reached.
pub fn call_at(
    socket: &Path,
    method: &str,
    path: &str,
    send: Option<(&str, &Value)>,
) -> Option<(u16, Value)> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .ok()?;
    let key = send.map(|(key, _)| key).filter(|key| !key.is_empty());
    let body = send.map(|(_, body)| body.to_string()).unwrap_or_default();
    let mut head = format!(
        "{method} {path} HTTP/1.1\r\nHost: smriti\r\nAuthorization: Bearer {TOKEN}\r\n\
         Content-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some(key) = key {
        head.push_str(&format!("Idempotency-Key: {key}\r\n"));
    }
    head.push_str("\r\n");
    head.push_str(&body);
    stream.write_all(head.as_bytes()).ok()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let status: u16 = text.split(' ').nth(1)?.parse().ok()?;
    let start = text.find("\r\n\r\n")? + 4;
    let value = serde_json::from_str(&text[start..]).unwrap_or(Value::Null);
    Some((status, value))
}

fn files_below(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}
