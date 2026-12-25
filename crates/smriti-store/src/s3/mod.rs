//! The S3-compatible place: a bucket (or a folder of one) on an object store that refuses a
//! second create of a name (`If-None-Match: *`). Keys are the place's keys verbatim under an
//! optional root, so the native layout's OCFL paths are the object names. Its bookkeeping lives
//! under `.smriti/`, a name no key can take.

mod list;
mod lock;
mod probe;
mod put;
pub mod request;

use std::collections::BTreeSet;
use std::io::Read;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use crate::error::{CloneRefusal, PlaceError};
use crate::fault::{FaultHook, NoFaults};
use crate::hold::HoldTable;
use crate::ids::{Mono, MonotonicClock, PlaceId, SystemClock};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Cloned, Head, HoldStatus, HoldTicket, ListEnd, Listed, Place, Receipt, Removed,
};
use crate::remote::http::Endpoint;
use crate::remote::sigv4::Credentials;
use crate::remote::wall::{SystemWallClock, WallClock};
use request::{Call, Client, status_error, success_text};

pub use probe::{StoreCapabilities, create_bucket};

/// The bookkeeping folder at the place's root inside the bucket.
const BOOKKEEPING: &str = ".smriti";
/// The first line of the id object.
const ID_HEADER: &str = "smriti-place 1";

/// Where the bucket is and how to sign for it.
#[derive(Clone, Debug)]
pub struct S3Config {
    /// `http://host:port`; `https://` needs a TLS terminator in front (see the docs).
    pub endpoint: String,
    /// The region signed for, for example `us-east-1`.
    pub region: String,
    /// The bucket.
    pub bucket: String,
    /// A folder inside the bucket that is the place's root; [`Prefix::root`] for the bucket.
    pub root: Prefix,
    /// The keys to sign with.
    pub credentials: Credentials,
}

/// How the store itself is asked to keep a held object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreLock {
    /// Holds live only in this running instance's table, as at a folder place.
    Off,
    /// A legal hold is set on the object while held; this instance lifts only its own, and
    /// only once its hold has ended. A legal hold of another instance refuses removal.
    LegalHold,
    /// A retention period is set until the hold's end plus `margin`, by the store's clock; it
    /// outlives a restart and refuses removal, by anyone, until it passes.
    Retention {
        /// Governance or compliance.
        mode: RetentionMode,
        /// Added to the hold's duration, against clock skew between this host and the store.
        margin: Duration,
    },
}

/// Object-lock retention modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetentionMode {
    /// `GOVERNANCE`: a privileged account may lift it.
    Governance,
    /// `COMPLIANCE`: nobody may shorten it.
    Compliance,
}

/// Bounds of an S3-compatible place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct S3Limits {
    /// Most entries one level of a listing may hold before it is refused. Default 64,000.
    pub entries_per_level_max: u32,
    /// Keys asked for per listing page. Default 1,000.
    pub page_keys: u32,
    /// Most holds at once. Default 4,096.
    pub holds_max: u32,
    /// Bytes read or written at a time. Default 64 KiB.
    pub buffer_bytes: u32,
    /// The bound on every read and write of a connection. Default 60 s.
    pub timeout: Duration,
    /// Small creates timed by a probe. Default 4.
    pub probe_samples: u32,
}

impl Default for S3Limits {
    fn default() -> Self {
        S3Limits {
            entries_per_level_max: 64_000,
            page_keys: 1_000,
            holds_max: 4_096,
            buffer_bytes: 65_536,
            timeout: Duration::from_secs(60),
            probe_samples: 4,
        }
    }
}

/// What an S3-compatible place is opened with.
#[derive(Clone)]
pub struct S3Setup {
    /// The monotonic clock holds are measured on.
    pub clock: Arc<dyn MonotonicClock>,
    /// The wall clock requests and retention dates use.
    pub wall: Arc<dyn WallClock>,
    /// Where writes are broken on purpose; [`NoFaults`] for real use.
    pub faults: Arc<dyn FaultHook>,
    /// This running instance's number.
    pub instance: u64,
    /// A local folder for the spool files a create streams from (its SHA-256 and length must
    /// be known before the request). Never on the store.
    pub spool: PathBuf,
    /// How the store keeps held objects.
    pub lock: StoreLock,
    /// The bounds.
    pub limits: S3Limits,
}

impl S3Setup {
    /// System clocks, no faults, no store lock and default limits.
    pub fn new(instance: u64, spool: PathBuf) -> S3Setup {
        S3Setup {
            clock: Arc::new(SystemClock::new()),
            wall: Arc::new(SystemWallClock),
            faults: Arc::new(NoFaults),
            instance,
            spool,
            lock: StoreLock::Off,
            limits: S3Limits::default(),
        }
    }
}

/// A bucket (or a folder of one) on an S3-compatible store, used as a place.
pub struct S3Place {
    client: Client,
    root: Prefix,
    id: PlaceId,
    setup: S3Setup,
    holds: Mutex<HoldTable>,
    /// Keys this instance set a legal hold on.
    legal: Mutex<BTreeSet<Key>>,
    spool_counter: AtomicU64,
}

impl S3Place {
    /// Makes the bucket folder a place with `id`, written by a conditional create. Refuses a
    /// store that does not refuse a second create, and a folder that is already a place.
    pub fn create(config: &S3Config, id: PlaceId, setup: S3Setup) -> Result<S3Place, PlaceError> {
        let place = S3Place::assemble(config, id, setup)?;
        place.require_conditional_create()?;
        let text = format!("{ID_HEADER}\n{id}\n");
        let name = place.bookkeeping_name("place-id");
        let mut call = Call::with_bytes("PUT", Some(&name), &[], text.as_bytes());
        call.headers
            .push(("if-none-match".to_owned(), "*".to_owned()));
        let response = place.client.call(call)?;
        if response.status == 412 {
            return Err(PlaceError::Remote(crate::error::RemoteFault::Status {
                status: 412,
                code: crate::error::StoreCode::PreconditionFailed,
            }));
        }
        let _body = success_text(response)?;
        Ok(place)
    }

    /// Opens the place at the bucket folder, knowing it by the UUID written on it.
    pub fn open(config: &S3Config, setup: S3Setup) -> Result<S3Place, PlaceError> {
        let mut place = S3Place::assemble(config, PlaceId::default(), setup)?;
        let name = place.bookkeeping_name("place-id");
        let response = place.client.call(Call::bare("GET", Some(&name), &[]))?;
        if response.status == 404 {
            return Err(PlaceError::NotAPlace);
        }
        let text = success_text(response)?;
        let mut lines = text.lines();
        if lines.next() != Some(ID_HEADER) {
            return Err(PlaceError::NotAPlace);
        }
        place.id = lines
            .next()
            .and_then(PlaceId::from_hex)
            .ok_or(PlaceError::NotAPlace)?;
        place.setup_holds();
        place.require_conditional_create()?;
        Ok(place)
    }

    /// Removes spool files left by creates that never finished. Always safe: a receipt names
    /// only objects at the store. Returns how many were removed.
    pub fn sweep_spool(&self) -> Result<u64, PlaceError> {
        put::sweep_spool(self)
    }

    fn assemble(config: &S3Config, id: PlaceId, setup: S3Setup) -> Result<S3Place, PlaceError> {
        let client = Client {
            endpoint: Endpoint::parse(&config.endpoint)?,
            region: config.region.clone(),
            bucket: config.bucket.clone(),
            credentials: config.credentials.clone(),
            wall: Arc::clone(&setup.wall),
            timeout: setup.limits.timeout,
        };
        let holds = HoldTable::new(id, setup.instance, setup.limits.holds_max);
        Ok(S3Place {
            client,
            root: config.root.clone(),
            id,
            setup,
            holds: Mutex::new(holds),
            legal: Mutex::new(BTreeSet::new()),
            spool_counter: AtomicU64::new(0),
        })
    }

    fn setup_holds(&mut self) {
        let table = HoldTable::new(self.id, self.setup.instance, self.setup.limits.holds_max);
        self.holds = Mutex::new(table);
    }

    /// The object name of `key` inside the bucket.
    fn object_name(&self, key: &Key) -> String {
        self.under_root(key.as_str())
    }

    fn bookkeeping_name(&self, file: &str) -> String {
        self.under_root(&format!("{BOOKKEEPING}/{file}"))
    }

    fn under_root(&self, name: &str) -> String {
        if self.root.as_str().is_empty() {
            name.to_owned()
        } else {
            format!("{}/{name}", self.root.as_str())
        }
    }

    fn lock_holds(&self) -> Result<MutexGuard<'_, HoldTable>, PlaceError> {
        self.holds
            .lock()
            .map_err(|_poisoned| PlaceError::Internal("hold table lock poisoned"))
    }

    fn lock_legal(&self) -> Result<MutexGuard<'_, BTreeSet<Key>>, PlaceError> {
        self.legal
            .lock()
            .map_err(|_poisoned| PlaceError::Internal("legal hold set lock poisoned"))
    }

    /// The size and version id of the object at `key`.
    fn stat(&self, key: &Key) -> Result<(u64, Option<String>), PlaceError> {
        let name = self.object_name(key);
        let response = self.client.call(Call::bare("HEAD", Some(&name), &[]))?;
        if response.status == 404 {
            return Err(PlaceError::NotFound(key.clone()));
        }
        if !(200..300).contains(&response.status) {
            return Err(status_error(response));
        }
        let size = response
            .header("content-length")
            .and_then(|text| text.parse::<u64>().ok())
            .ok_or(PlaceError::Remote(
                crate::error::RemoteFault::MalformedResponse,
            ))?;
        let version = response.header("x-amz-version-id").map(str::to_owned);
        Ok((size, version.filter(|text| text != "null")))
    }
}

impl Place for S3Place {
    fn id(&self) -> PlaceId {
        self.id
    }

    fn now(&self) -> Mono {
        self.setup.clock.now()
    }

    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError> {
        put::put_new(self, key, source)
    }

    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError> {
        let name = self.object_name(key);
        let response = self.client.call(Call::bare("GET", Some(&name), &[]))?;
        match response.status {
            404 => Err(PlaceError::NotFound(key.clone())),
            200 => Ok(Box::new(response.into_reader())),
            _other => Err(status_error(response)),
        }
    }

    fn head(&self, key: &Key) -> Result<Head, PlaceError> {
        let (size, _version) = self.stat(key)?;
        Ok(Head { size })
    }

    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError> {
        list::list(self, prefix, visit)
    }

    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError> {
        lock::hold(self, key, duration)
    }

    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError> {
        let now = self.now();
        self.lock_holds()?.status(ticket, now)
    }

    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError> {
        lock::remove(self, key, before)
    }

    fn clone_to(&self, _key: &Key, _destination: &Path) -> Result<Cloned, PlaceError> {
        Err(PlaceError::CloneRefused {
            reason: CloneRefusal::NotByThisPlace,
            os_code: None,
        })
    }

    fn probe(&self) -> Result<Capabilities, PlaceError> {
        probe::probe(self)
    }
}
