//! The key ring of an archive's home: the data keys of sealed places (one per object, one for
//! the bookkeeping), each wrapped by its tenant's key-encryption key (KEK), and the KEKs with
//! their offline escrow. Places never hold a key: a sealed file names its data key by id, and
//! the ring, a [`FileKeys`], gives it back. The ring reads the key ledger again whenever it
//! grew, so a KEK made, escrowed or retired by another process is seen at the next file.
//!
//! The tenant of an object is the value of its `tenant` label as the intake request carries
//! it (`smriti-labels` on an upload, labels on an offer), else the archive's own tenant. It is
//! fixed when the object's data key is made; a later label of another tenant is refused.

mod data_keys;
mod intake;
mod lifecycle;
mod refusal;
mod shelf;
mod shelving;
mod shredding;
mod tenant;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use smriti_store::{DataKey, DataKeyId, FileKey, FileKeys, Key, Owner, PlaceError};

pub use data_keys::{DATA_KEYS_FOLDER, Entry};
pub use lifecycle::{
    EscrowRequest, Rewrapped, escrow_tenant_key, new_tenant_key, rewrap_tenant, rewrap_tenant_with,
};
pub use refusal::KeyError;
pub use shelf::{SHELF_FOLDER, ShelfItem};
pub use shelving::{RecoverRequest, Recovered, Shelved, recover_tenant};
pub use shredding::{DestroyedKeys, destroy_data_key, destroy_tenant_keys};
pub use tenant::{
    ARCHIVE_TENANT, KeyWrapping, LedgerState, LocalKeks, TENANT_KEYS_FOLDER, TENANT_LABEL,
    TenantKeys, TenantName, WrapError, kek_path,
};

use crate::key_ledger::{KEY_LEDGER_FILE, KeyId, read_key_ledger};

/// A sealed copy's place id and the SHA-256 of its sealed bytes.
pub type CopyDigest = ([u8; 16], [u8; 32]);

/// Unwrapped data keys kept in memory at most; the cache is emptied when it is full.
const CACHE_KEYS_MAX: usize = 4_096;
/// Components of an object folder of the native layout: three tuples and the folder.
const OBJECT_FOLDER_PARTS: [usize; 4] = [3, 3, 3, 64];

/// Where the KEKs come from.
enum Wrapper {
    /// The KEK files in the home, read again with the ledger. Boxed: the ledger's state is
    /// large.
    Local(Box<LocalKeks>),
    /// A host's own: a KMS or an HSM.
    Custom(Box<dyn KeyWrapping>),
}

/// What the ring holds in memory.
struct RingState {
    ledger_bytes: Option<u64>,
    state: LedgerState,
    wrapper: Wrapper,
    /// Object folders at places, and the object each holds.
    folders: BTreeMap<String, [u8; 32]>,
    /// The tenant an object was offered for, until its data key is made.
    pending: BTreeMap<[u8; 32], TenantName>,
    cache: BTreeMap<DataKeyId, FileKey>,
    /// Shelf items known written this run: data key, KEK, place.
    shelved: BTreeSet<([u8; 16], KeyId, [u8; 16])>,
    /// Places the ledger is known to record as having held a shelf.
    noted: BTreeSet<[u8; 16]>,
}

/// The archive's key ring, shared by its sealed places.
pub struct KeyRing {
    home: PathBuf,
    inner: Mutex<RingState>,
}

impl std::fmt::Debug for KeyRing {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "KeyRing({})", self.home.display())
    }
}

impl KeyRing {
    /// The ring of `home`, its KEKs the key files there.
    pub fn open(home: &Path) -> Result<Arc<KeyRing>, KeyError> {
        let lines = read_key_ledger(home).map_err(|error| KeyError::Home {
            operation: "read key ledger",
            error: std::io::Error::other(error.to_string()),
        })?;
        let local = LocalKeks::new(home, &lines);
        let state = local.state().clone();
        Ok(KeyRing::with(home, state, Wrapper::Local(Box::new(local))))
    }

    /// The ring of `home` with the host's own KEKs (a KMS or an HSM); the ledger still records
    /// what happens to data keys.
    pub fn with_wrapping(
        home: &Path,
        wrapping: Box<dyn KeyWrapping>,
    ) -> Result<Arc<KeyRing>, KeyError> {
        let ring = KeyRing::open(home)?;
        if let Ok(mut held) = ring.inner.lock() {
            held.wrapper = Wrapper::Custom(wrapping);
        }
        Ok(ring)
    }

    fn with(home: &Path, state: LedgerState, wrapper: Wrapper) -> Arc<KeyRing> {
        let held = RingState {
            ledger_bytes: ledger_bytes(home),
            state,
            wrapper,
            folders: BTreeMap::new(),
            pending: BTreeMap::new(),
            cache: BTreeMap::new(),
            shelved: BTreeSet::new(),
            noted: BTreeSet::new(),
        };
        Arc::new(KeyRing {
            home: home.to_path_buf(),
            inner: Mutex::new(held),
        })
    }

    /// The home the ring keeps its keys in.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The ring's state, the ledger read again if it grew.
    fn held(&self) -> Result<MutexGuard<'_, RingState>, KeyError> {
        let mut held = self
            .inner
            .lock()
            .map_err(|_poisoned| KeyError::Place(PlaceError::Internal("key ring poisoned")))?;
        let now = ledger_bytes(&self.home);
        if now != held.ledger_bytes {
            let lines = read_key_ledger(&self.home).map_err(|error| KeyError::Home {
                operation: "read key ledger",
                error: std::io::Error::other(error.to_string()),
            })?;
            let local = LocalKeks::new(&self.home, &lines);
            held.state = local.state().clone();
            if let Wrapper::Local(old) = &mut held.wrapper {
                **old = local;
            }
            held.ledger_bytes = now;
            held.cache.clear();
        }
        Ok(held)
    }

    /// What the ledger says of tenants' keys and destroyed data keys, now.
    pub fn ledger_state(&self) -> Result<LedgerState, KeyError> {
        Ok(self.held()?.state.clone())
    }

    /// The tenant's current KEK, refused unless its escrow is confirmed.
    pub fn require_escrow(&self, tenant: &TenantName) -> Result<KeyId, KeyError> {
        let held = self.held()?;
        Ok(wrapping(&held).current(tenant)?)
    }

    /// Admits an object for intake as `tenant`'s: refused while the tenant's KEK has no
    /// confirmed escrow, or when the object's data key belongs to another tenant.
    pub fn admit(&self, object: [u8; 32], tenant: TenantName) -> Result<(), KeyError> {
        let _kek = self.require_escrow(&tenant)?;
        if let Some(entry) = self.entry_of(&object)?
            && entry.tenant != tenant
        {
            return Err(KeyError::TenantMismatch {
                object: smriti_core::ObjectId(object),
                holder: entry.tenant,
            });
        }
        let mut held = self.held()?;
        let _old = held.pending.insert(object, tenant);
        Ok(())
    }

    /// Names the folder `folder` of `object` at the places, before its files are written, and
    /// the tenant its labels give when no offer named one.
    pub fn prepare(&self, object: [u8; 32], folder: String, tenant: Option<TenantName>) {
        if let Ok(mut held) = self.held() {
            let _old = held.folders.insert(folder, object);
            if let Some(tenant) = tenant {
                let _kept = held.pending.entry(object).or_insert(tenant);
            }
        }
    }

    /// The data-key entry of `object`, if it has one.
    pub fn entry_of(&self, object: &[u8; 32]) -> Result<Option<Entry>, KeyError> {
        let Some(id) = data_keys::read_pointer(&data_keys::object_path(&self.home, object))
            .map_err(KeyError::home("read data key"))?
        else {
            return Ok(None);
        };
        data_keys::read_entry(&self.home, &id).map_err(KeyError::home("read data key"))
    }

    /// Records the ciphertext digest of a sealed copy of `object` written at `place`.
    pub fn record_copy(
        &self,
        object: &[u8; 32],
        place: &[u8; 16],
        digest: &[u8; 32],
    ) -> Result<(), KeyError> {
        data_keys::append_copy(&self.home, object, place, digest)
            .map_err(KeyError::home("record copy"))
    }

    /// The ciphertext digests of `object`'s sealed copies, by place, in the order written.
    pub fn copy_digests(&self, object: &[u8; 32]) -> Result<Vec<CopyDigest>, KeyError> {
        data_keys::read_copies(&self.home, object).map_err(KeyError::home("read copies"))
    }

    /// The entry of `owner`'s data key, if the home holds one.
    pub fn entry_for(&self, owner: Owner) -> Result<Option<Entry>, KeyError> {
        let pointer = match owner {
            Owner::Object(object) => return self.entry_of(&object),
            Owner::Archive => data_keys::archive_path(&self.home),
        };
        let Some(id) =
            data_keys::read_pointer(&pointer).map_err(KeyError::home("read data key"))?
        else {
            return Ok(None);
        };
        data_keys::read_entry(&self.home, &id).map_err(KeyError::home("read data key"))
    }

    /// The data key `id`, unwrapped.
    pub(crate) fn unwrapped(&self, id: &DataKeyId) -> Result<FileKey, KeyError> {
        self.existing(id)
    }

    /// True when `entry`'s item was written to the shelf of `place` this run.
    pub(crate) fn is_shelved(&self, entry: &Entry, place: smriti_core::PlaceId) -> bool {
        self.inner
            .lock()
            .is_ok_and(|held| held.shelved.contains(&(entry.id.0, entry.kek, place.0)))
    }

    /// Notes that `entry`'s item is on the shelf of `place`.
    pub(crate) fn mark_shelved(&self, entry: &Entry, place: smriti_core::PlaceId) {
        if let Ok(mut held) = self.inner.lock() {
            let _new = held.shelved.insert((entry.id.0, entry.kek, place.0));
        }
    }

    /// Records, once, that `place` holds a shelf: the durable record of every place that ever
    /// held one, kept in the ledger. Best effort: the shelf stands either way.
    pub(crate) fn note_shelf_place(&self, place: smriti_core::PlaceId) {
        let known = self.held().map_or(true, |held| {
            held.noted.contains(&place.0) || held.state.shelf_places.contains(&place)
        });
        let event = crate::key_ledger::KeyEvent::ShelfPlace { place };
        if (known || lifecycle::record(&self.home, wall_ms(), event).is_ok())
            && let Ok(mut held) = self.inner.lock()
        {
            let _new = held.noted.insert(place.0);
        }
    }

    /// Starts the record of shelf places, once.
    pub(crate) fn start_tracking(&self) -> Result<(), KeyError> {
        if self.ledger_state()?.tracked_since.is_none() {
            let event = crate::key_ledger::KeyEvent::PlacesTracked;
            let _seq = lifecycle::record(&self.home, wall_ms(), event)?;
        }
        Ok(())
    }

    /// Forgets the unwrapped keys held in memory (after a shred or a rewrap).
    pub(crate) fn forget(&self) {
        if let Ok(mut held) = self.inner.lock() {
            held.cache.clear();
            held.shelved.clear();
            held.ledger_bytes = None;
        }
    }

    /// The data key `id`, unwrapped.
    fn existing(&self, id: &DataKeyId) -> Result<FileKey, KeyError> {
        let mut held = self.held()?;
        if let Some(file) = held.cache.get(id) {
            return Ok(file.clone());
        }
        let Some(entry) =
            data_keys::read_entry(&self.home, id).map_err(KeyError::home("read data key"))?
        else {
            return Err(if held.state.destroyed_data.contains_key(&id.0) {
                KeyError::Destroyed
            } else {
                KeyError::Place(PlaceError::Sealing(smriti_store::SealFault::KeyUnknown))
            });
        };
        let key = wrapping(&held).unwrap(&entry.tenant, &entry.kek, &entry.wrapped)?;
        let file = FileKey {
            id: entry.id,
            key,
            owner: entry.owner,
        };
        remember(&mut held, &file);
        Ok(file)
    }

    /// The data key of `owner`, made (and wrapped under its tenant's current KEK) when it has
    /// none yet.
    fn for_owner(&self, owner: Owner) -> Result<FileKey, KeyError> {
        let pointer = match owner {
            Owner::Object(object) => data_keys::object_path(&self.home, &object),
            Owner::Archive => data_keys::archive_path(&self.home),
        };
        if let Some(id) =
            data_keys::read_pointer(&pointer).map_err(KeyError::home("read data key"))?
        {
            return self.existing(&id);
        }
        let mut held = self.held()?;
        let tenant = match owner {
            Owner::Object(object) => held.pending.get(&object).copied(),
            Owner::Archive => None,
        }
        .unwrap_or_else(TenantName::archive);
        let kek = wrapping(&held).current(&tenant)?;
        let key = DataKey::random().map_err(KeyError::Place)?;
        let entry = Entry {
            id: DataKeyId::random().map_err(KeyError::Place)?,
            tenant,
            owner,
            kek,
            wrapped: wrapping(&held).wrap(&tenant, &kek, &key)?,
            created_ms: wall_ms(),
        };
        data_keys::write_new(&self.home, &entry, &pointer)
            .map_err(KeyError::home("write data key"))?;
        let file = FileKey {
            id: entry.id,
            key,
            owner,
        };
        remember(&mut held, &file);
        Ok(file)
    }

    /// Whose the file at `path` is: an object whose folder was named, an object set aside, or
    /// the archive. A file in an object folder never named is refused: it would be sealed with
    /// the bookkeeping's key and escape its object's shredding.
    fn owner_of(&self, path: &str) -> Result<Owner, KeyError> {
        if let Some(rest) = path.strip_prefix("aside/") {
            let object = rest.split('/').next().and_then(data_keys::hex::<32>);
            return Ok(object.map_or(Owner::Archive, Owner::Object));
        }
        let folder = path.rsplit_once('/').map_or("", |(folder, _name)| folder);
        if let Some(object) = self.held()?.folders.get(folder) {
            return Ok(Owner::Object(*object));
        }
        if is_object_folder(folder) {
            return Err(KeyError::Place(PlaceError::Internal(
                "an object's file written before its object was named to the key ring",
            )));
        }
        Ok(Owner::Archive)
    }
}

impl FileKeys for KeyRing {
    fn for_new(&self, key: &Key) -> Result<FileKey, PlaceError> {
        let owner = self.owner_of(key.as_str()).map_err(KeyError::place_error)?;
        self.for_owner(owner).map_err(KeyError::place_error)
    }

    fn for_existing(&self, id: &DataKeyId) -> Result<FileKey, PlaceError> {
        self.existing(id).map_err(KeyError::place_error)
    }
}

fn wrapping(held: &RingState) -> &dyn KeyWrapping {
    match &held.wrapper {
        Wrapper::Local(local) => local.as_ref(),
        Wrapper::Custom(custom) => custom.as_ref(),
    }
}

fn remember(held: &mut RingState, file: &FileKey) {
    if held.cache.len() >= CACHE_KEYS_MAX {
        held.cache.clear();
    }
    let _old = held.cache.insert(file.id, file.clone());
}

/// The ledger's length in bytes; none when it is not there.
fn ledger_bytes(home: &Path) -> Option<u64> {
    std::fs::metadata(home.join(KEY_LEDGER_FILE))
        .ok()
        .map(|meta| meta.len())
}

/// True for `aaa/bbb/ccc/<64 hex>`, an object folder of the native layout.
fn is_object_folder(folder: &str) -> bool {
    let parts: Vec<&str> = folder.split('/').collect();
    parts.len() == OBJECT_FOLDER_PARTS.len()
        && parts.iter().zip(OBJECT_FOLDER_PARTS).all(|(part, length)| {
            part.len() == length && part.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

/// Milliseconds since 1970 by the host's wall clock; 0 if it stands before.
pub(crate) fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_folders_are_told_apart() {
        let digest = "ab".repeat(32);
        assert!(is_object_folder(&format!("0ab/1cd/2ef/{digest}")));
        assert!(!is_object_folder("journal/0001"));
        assert!(!is_object_folder(&format!("0ab/1cd/{digest}")));
    }
}
