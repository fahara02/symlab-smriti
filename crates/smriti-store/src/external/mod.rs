//! A read-only external place over HTTP: a store run by someone else, which counts as a copy on
//! its own declared domain but is never written, held or removed by this crate. Every such
//! request is refused with [`Refusal::ReadOnly`]; only `GET` and `HEAD` are ever sent. Objects
//! are found by a URL template (`{base}/{key}`), optionally listed from a listing address, and
//! checked by a digest header or a full `GET` (see [`CheckSchedule`]).

mod check;

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::digest;
use crate::error::{CloneRefusal, PlaceError, Refusal, RemoteFault, StoreCode};
use crate::ids::{Mono, MonotonicClock, PlaceId, Sha256Bytes, SystemClock, to_hex};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Capability, Cloned, FsyncCost, Head, HoldStatus, HoldTicket, ListEnd, Listed,
    Place, Receipt, Removed,
};
use crate::remote::http::{self, Body, Endpoint, Request, Response};
use crate::remote::{base64, sigv4};

pub use check::{CheckMode, CheckSchedule, CheckedBy, DigestHeader, ExternalCheck};

/// What an external store is.
#[derive(Clone, Debug)]
pub struct ExternalConfig {
    /// The place's UUID, given by the host (an external store has none written on it).
    pub id: PlaceId,
    /// `http://host[:port][/path]`, what `{base}` stands for.
    pub base: String,
    /// The address of one object: `{base}`, `{key}` (the whole key) and `{name}` (its last
    /// component) are replaced. For example `{base}/{key}` or `{base}/objects/{name}`.
    pub template: String,
    /// The address of a listing (lines `<key> <size>`), if the store offers one.
    pub listing: Option<String>,
    /// Where the store sends an object's SHA-256.
    pub digest: DigestHeader,
    /// The failure domain a person declared for it, as text (for example `site-b/service`).
    pub domain: String,
}

/// Bounds of an external place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalLimits {
    /// The bound on every read and write of a connection. Default 60 s.
    pub timeout: Duration,
    /// Most entries a listing may hold. Default 64,000.
    pub listing_entries_max: u32,
    /// Most bytes a listing may have. Default 8 MiB.
    pub listing_bytes_max: u64,
    /// Bytes hashed at a time. Default 64 KiB.
    pub buffer_bytes: u32,
}

impl Default for ExternalLimits {
    fn default() -> Self {
        ExternalLimits {
            timeout: Duration::from_secs(60),
            listing_entries_max: 64_000,
            listing_bytes_max: 8_388_608,
            buffer_bytes: 65_536,
        }
    }
}

/// An external store, read-only to Smriti.
pub struct ExternalPlace {
    config: ExternalConfig,
    clock: Arc<dyn MonotonicClock>,
    limits: ExternalLimits,
}

impl ExternalPlace {
    /// An external place; its base address is checked now, nothing is sent.
    pub fn new(config: ExternalConfig, limits: ExternalLimits) -> Result<Self, PlaceError> {
        let _endpoint = Endpoint::parse(&config.base)?;
        Ok(ExternalPlace {
            config,
            clock: Arc::new(SystemClock::new()),
            limits,
        })
    }

    /// The same place measuring time on `clock`.
    pub fn with_clock(mut self, clock: Arc<dyn MonotonicClock>) -> Self {
        self.clock = clock;
        self
    }

    /// The failure domain a person declared for it.
    pub fn domain(&self) -> &str {
        &self.config.domain
    }

    /// Checks the object at `key` against `expected` by `mode`.
    pub fn check(
        &self,
        key: &Key,
        expected: &Sha256Bytes,
        mode: CheckMode,
    ) -> Result<ExternalCheck, PlaceError> {
        match mode {
            CheckMode::FullGet => self.check_full(key, expected),
            CheckMode::DigestHeader => self.check_header(key, expected),
        }
    }

    fn check_full(&self, key: &Key, expected: &Sha256Bytes) -> Result<ExternalCheck, PlaceError> {
        let mut reader = match self.get(key) {
            Ok(reader) => reader,
            Err(PlaceError::NotFound(_)) => return Ok(ExternalCheck::Missing),
            Err(error) => return Err(error),
        };
        let (_size, seen) = digest::sha256_of(&mut reader, self.limits.buffer_bytes)
            .map_err(PlaceError::io("hash external object"))?;
        Ok(verdict(seen == *expected, CheckedBy::FullHash))
    }

    fn check_header(&self, key: &Key, expected: &Sha256Bytes) -> Result<ExternalCheck, PlaceError> {
        let response = self.send("HEAD", &self.object_url(key))?;
        if response.status == 404 {
            return Ok(ExternalCheck::Missing);
        }
        let response = success(response)?;
        let seen = match &self.config.digest {
            DigestHeader::None => None,
            DigestHeader::HexSha256(name) => response.header(name).map(str::to_ascii_lowercase),
            DigestHeader::ReprDigest => response.header("repr-digest").and_then(repr_sha256),
        };
        Ok(match seen {
            Some(hex) => verdict(hex == to_hex(expected), CheckedBy::DigestHeader),
            None => ExternalCheck::NoDigestHeader,
        })
    }

    /// The address of `key` by the template.
    fn object_url(&self, key: &Key) -> String {
        let name = key.components().last().unwrap_or("");
        self.config
            .template
            .replace("{base}", self.config.base.trim_end_matches('/'))
            .replace("{key}", key.as_str())
            .replace("{name}", name)
    }

    fn send(&self, method: &str, url: &str) -> Result<Response, PlaceError> {
        let endpoint = Endpoint::parse(url)?;
        let target = format!("/{}", sigv4::uri_encode(endpoint.base(), true));
        let request = Request {
            method,
            target: &target,
            headers: &[],
            body: Body::Empty,
        };
        http::send(&endpoint, request, self.limits.timeout)
    }

    fn read_listing(&self, url: &str) -> Result<Vec<Listed>, PlaceError> {
        let body = success(self.send("GET", url)?)?.read_capped(self.limits.listing_bytes_max)?;
        let text = String::from_utf8(body)
            .map_err(|_bad| PlaceError::Remote(RemoteFault::MalformedResponse))?;
        let mut entries = Vec::new();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let (key, size) = line
                .trim()
                .split_once(' ')
                .ok_or(PlaceError::Remote(RemoteFault::MalformedResponse))?;
            let size = size
                .trim()
                .parse::<u64>()
                .map_err(|_bad| PlaceError::Remote(RemoteFault::MalformedResponse))?;
            if u32::try_from(entries.len()).unwrap_or(u32::MAX) >= self.limits.listing_entries_max {
                return Err(PlaceError::DirectoryTooLarge {
                    entries_max: self.limits.listing_entries_max,
                });
            }
            entries.push(Listed {
                key: Key::new(key)?,
                size,
            });
        }
        entries.sort_by(|left, right| left.key.components().cmp(right.key.components()));
        Ok(entries)
    }
}

fn verdict(same: bool, by: CheckedBy) -> ExternalCheck {
    if same {
        ExternalCheck::Matches(by)
    } else {
        ExternalCheck::Differs(by)
    }
}

/// The SHA-256 in hexadecimal from `sha-256=:<base64>:`, among other digests.
fn repr_sha256(value: &str) -> Option<String> {
    value.split(',').find_map(|part| {
        let encoded = part.trim().strip_prefix("sha-256=:")?.strip_suffix(':')?;
        let bytes = base64::decode(encoded)?;
        (bytes.len() == 32).then(|| to_hex(&bytes))
    })
}

/// The response if it is a success, else the typed fault.
fn success(response: Response) -> Result<Response, PlaceError> {
    if (200..300).contains(&response.status) {
        Ok(response)
    } else {
        Err(PlaceError::Remote(RemoteFault::Status {
            status: response.status,
            code: StoreCode::Other,
        }))
    }
}

/// Whether `key` lies under `prefix`.
fn under(key: &Key, prefix: &Prefix) -> bool {
    let mut components = key.components();
    prefix
        .components()
        .all(|wanted| components.next() == Some(wanted))
}

const READ_ONLY: PlaceError = PlaceError::Refused(Refusal::ReadOnly);

impl Place for ExternalPlace {
    fn id(&self) -> PlaceId {
        self.config.id
    }

    fn now(&self) -> Mono {
        self.clock.now()
    }

    fn put_new(&self, _key: &Key, _source: &mut dyn Read) -> Result<Receipt, PlaceError> {
        Err(READ_ONLY)
    }

    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError> {
        let response = self.send("GET", &self.object_url(key))?;
        if response.status == 404 {
            return Err(PlaceError::NotFound(key.clone()));
        }
        Ok(Box::new(success(response)?.into_reader()))
    }

    fn head(&self, key: &Key) -> Result<Head, PlaceError> {
        let response = self.send("HEAD", &self.object_url(key))?;
        if response.status == 404 {
            return Err(PlaceError::NotFound(key.clone()));
        }
        let size = success(response)?
            .header("content-length")
            .and_then(|text| text.parse::<u64>().ok())
            .ok_or(PlaceError::Remote(RemoteFault::MalformedResponse))?;
        Ok(Head { size })
    }

    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError> {
        let url = self
            .config
            .listing
            .as_deref()
            .ok_or(PlaceError::Refused(Refusal::NotOffered))?
            .replace("{base}", self.config.base.trim_end_matches('/'));
        let mut count: u64 = 0;
        for listed in self.read_listing(&url)? {
            if !under(&listed.key, prefix) {
                continue;
            }
            count = count.saturating_add(1);
            if visit(listed).is_break() {
                return Ok(ListEnd::Stopped { count });
            }
        }
        Ok(ListEnd::Complete { count })
    }

    fn hold(&self, _key: &Key, _duration: Duration) -> Result<HoldTicket, PlaceError> {
        Err(READ_ONLY)
    }

    fn hold_status(&self, _ticket: &HoldTicket) -> Result<HoldStatus, PlaceError> {
        Err(READ_ONLY)
    }

    fn remove(&self, _key: &Key, _before: Mono) -> Result<Removed, PlaceError> {
        Err(READ_ONLY)
    }

    fn clone_to(&self, _key: &Key, _destination: &Path) -> Result<Cloned, PlaceError> {
        Err(PlaceError::CloneRefused {
            reason: CloneRefusal::NotByThisPlace,
            os_code: None,
        })
    }

    fn probe(&self) -> Result<Capabilities, PlaceError> {
        Ok(Capabilities {
            reflink: Capability::No,
            rename_no_replace: Capability::No,
            directory_sync: Capability::No,
            cache_drop_advice: Capability::No,
            fsync_cost: FsyncCost::default(),
        })
    }
}
