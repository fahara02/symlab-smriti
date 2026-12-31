//! Tenants and their key-encryption keys (KEKs). A tenant is named by the object's `tenant`
//! label, or is the archive itself (`archive`), which also owns the bookkeeping. Each KEK is a
//! key file in the home (`tenant-keys/<tenant>/<kek id>.key`, mode 0600 on unix), escrowed
//! offline in a bundle sealed under a person's passphrase. What happened to every KEK is read
//! from the key ledger: the newest one created, neither retired nor destroyed, is current.
//!
//! [`KeyWrapping`] is the seam for a KMS or an HSM later: it wraps, unwraps and rewraps data
//! keys, and never sees a byte of data. [`LocalKeks`] is the implementation shipped: the KEK
//! files in the home.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use smriti_store::{
    DataKey, PlaceError, PlaceLocation, SealFault, SealKey, WRAPPED_KEY_BYTES, to_hex,
    unwrap_data_key, wrap_data_key,
};

use crate::key_ledger::{KeyEvent, KeyId, LedgerLine};

/// The folder of the KEK files in the home.
pub const TENANT_KEYS_FOLDER: &str = "tenant-keys";
/// The tenant of objects offered without a `tenant` label, and of the bookkeeping.
pub const ARCHIVE_TENANT: &str = "archive";
/// The label whose value names an object's tenant.
pub const TENANT_LABEL: &str = "tenant";
/// The longest tenant name, in bytes.
pub const TENANT_BYTES_MAX: usize = 64;

/// A tenant's name: 1 to 64 bytes of `a-z`, `0-9`, `.`, `_` and `-`, starting with a letter or
/// a digit. Kept in a fixed array so the ledger's events stay `Copy`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TenantName {
    bytes: [u8; TENANT_BYTES_MAX],
    length: u8,
}

impl TenantName {
    /// The name in `text`, if it is one.
    pub fn new(text: &str) -> Option<TenantName> {
        let allowed = |byte: &u8| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        };
        let first = text.as_bytes().first()?;
        let first_ok = first.is_ascii_lowercase() || first.is_ascii_digit();
        if !first_ok || text.len() > TENANT_BYTES_MAX || !text.as_bytes().iter().all(allowed) {
            return None;
        }
        let mut bytes = [0_u8; TENANT_BYTES_MAX];
        for (slot, byte) in bytes.iter_mut().zip(text.as_bytes()) {
            *slot = *byte;
        }
        let length = u8::try_from(text.len()).ok()?;
        Some(TenantName { bytes, length })
    }

    /// The archive's own tenant.
    pub fn archive() -> TenantName {
        TenantName::new(ARCHIVE_TENANT).unwrap_or(TenantName {
            bytes: [b'a'; TENANT_BYTES_MAX],
            length: 1,
        })
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        let length = usize::from(self.length);
        let bytes = self.bytes.get(..length).unwrap_or_default();
        std::str::from_utf8(bytes).unwrap_or("")
    }

    /// True for the archive's own tenant.
    pub fn is_archive(&self) -> bool {
        self.as_str() == ARCHIVE_TENANT
    }
}

impl std::fmt::Debug for TenantName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "TenantName({})", self.as_str())
    }
}

impl std::fmt::Display for TenantName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One tenant's KEKs as the ledger tells them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TenantKeys {
    /// Every KEK created, oldest first.
    pub created: Vec<KeyId>,
    /// Those with an escrow bundle recorded.
    pub escrowed: BTreeSet<KeyId>,
    /// Those retired: no longer wrapping new data keys.
    pub retired: BTreeSet<KeyId>,
    /// Those destroyed, with the moment.
    pub destroyed: BTreeMap<KeyId, u64>,
}

impl TenantKeys {
    /// The KEK that wraps new data keys: the newest neither retired nor destroyed.
    pub fn current(&self) -> Option<KeyId> {
        self.created
            .iter()
            .rev()
            .find(|kek| !self.retired.contains(*kek) && !self.destroyed.contains_key(*kek))
            .copied()
    }

    /// KEKs neither retired nor destroyed, other than the current one.
    pub fn others_alive(&self) -> Vec<KeyId> {
        let current = self.current();
        self.created
            .iter()
            .filter(|kek| Some(**kek) != current)
            .filter(|kek| !self.retired.contains(*kek) && !self.destroyed.contains_key(*kek))
            .copied()
            .collect()
    }
}

/// What the key ledger says of tenants' KEKs and of destroyed data keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerState {
    /// Each tenant's KEKs.
    pub tenants: BTreeMap<TenantName, TenantKeys>,
    /// Destroyed data keys: id, then the object and the moment.
    pub destroyed_data: BTreeMap<[u8; 16], ([u8; 32], u64)>,
    /// Places whose shelf kept a copy of a destroyed data key, by the key's id.
    pub copies_left: BTreeMap<[u8; 16], Vec<smriti_core::PlaceId>>,
    /// Copies left that were taken off their shelf when the place came back: place, moment.
    pub copies_removed: BTreeMap<[u8; 16], Vec<(smriti_core::PlaceId, u64)>>,
    /// Places no longer configured that held a shelf when a data key was destroyed.
    pub keys_unconfigured: BTreeMap<[u8; 16], Vec<smriti_core::PlaceId>>,
    /// Places no longer configured that held a sealed copy when its data key was destroyed.
    pub copies_unconfigured: BTreeMap<[u8; 16], Vec<smriti_core::PlaceId>>,
    /// Destroyed data keys made before places were tracked.
    pub configured_only: BTreeSet<[u8; 16]>,
    /// When the record of shelf places began.
    pub tracked_since: Option<u64>,
    /// Every place that ever held a shelf.
    pub shelf_places: BTreeSet<smriti_core::PlaceId>,
}

impl LedgerState {
    /// The state the ledger's `lines` give.
    pub fn of(lines: &[LedgerLine]) -> LedgerState {
        let mut state = LedgerState::default();
        let mut owner: BTreeMap<KeyId, TenantName> = BTreeMap::new();
        for line in lines {
            state.apply(line, &mut owner);
        }
        state
    }

    fn tenant_of(
        &mut self,
        kek: &KeyId,
        owner: &BTreeMap<KeyId, TenantName>,
    ) -> Option<&mut TenantKeys> {
        let tenant = owner.get(kek)?;
        self.tenants.get_mut(tenant)
    }

    fn apply(&mut self, line: &LedgerLine, owner: &mut BTreeMap<KeyId, TenantName>) {
        match line.event {
            KeyEvent::TenantKeyCreated { tenant, kek } => {
                let _old = owner.insert(kek, tenant);
                self.tenants.entry(tenant).or_default().created.push(kek);
            }
            KeyEvent::Escrowed { key, .. } => {
                if let Some(keys) = self.tenant_of(&key, owner) {
                    let _new = keys.escrowed.insert(key);
                }
            }
            KeyEvent::Retired(key) => {
                if let Some(keys) = self.tenant_of(&key, owner) {
                    let _new = keys.retired.insert(key);
                }
            }
            KeyEvent::TenantKeyDestroyed { tenant, kek } => {
                let keys = self.tenants.entry(tenant).or_default();
                let _old = keys.destroyed.insert(kek, line.at_ms);
            }
            KeyEvent::DataKeyDestroyed { key, object } => {
                let _old = self.destroyed_data.insert(key, (object, line.at_ms));
            }
            KeyEvent::Created(_)
            | KeyEvent::Sealed { .. }
            | KeyEvent::Shredded(_)
            | KeyEvent::Rewrapped { .. } => {}
            KeyEvent::KeyCopyLeft { .. }
            | KeyEvent::KeyCopyRemoved { .. }
            | KeyEvent::KeyCopyUnconfigured { .. }
            | KeyEvent::CopyUnconfigured { .. }
            | KeyEvent::ConfiguredOnly { .. }
            | KeyEvent::PlacesTracked
            | KeyEvent::ShelfPlace { .. } => self.apply_place(line),
        }
    }

    /// The events of shelves and copies at places.
    fn apply_place(&mut self, line: &LedgerLine) {
        match line.event {
            KeyEvent::KeyCopyLeft { key, place } => {
                self.copies_left.entry(key).or_default().push(place);
            }
            KeyEvent::KeyCopyRemoved { key, place } => {
                let removed = self.copies_removed.entry(key).or_default();
                removed.push((place, line.at_ms));
            }
            KeyEvent::KeyCopyUnconfigured { key, place } => {
                self.keys_unconfigured.entry(key).or_default().push(place);
            }
            KeyEvent::CopyUnconfigured { key, place } => {
                self.copies_unconfigured.entry(key).or_default().push(place);
            }
            KeyEvent::ConfiguredOnly { key } => {
                let _new = self.configured_only.insert(key);
            }
            KeyEvent::PlacesTracked => {
                self.tracked_since = self.tracked_since.or(Some(line.at_ms));
            }
            KeyEvent::ShelfPlace { place } => {
                let _new = self.shelf_places.insert(place);
            }
            KeyEvent::Created(_)
            | KeyEvent::Escrowed { .. }
            | KeyEvent::Sealed { .. }
            | KeyEvent::Retired(_)
            | KeyEvent::Shredded(_)
            | KeyEvent::TenantKeyCreated { .. }
            | KeyEvent::Rewrapped { .. }
            | KeyEvent::TenantKeyDestroyed { .. }
            | KeyEvent::DataKeyDestroyed { .. } => {}
        }
    }

    /// True when the copy of data key `id` left at `place` is still there by the ledger.
    pub fn copy_still_left(&self, id: &[u8; 16], place: smriti_core::PlaceId) -> bool {
        let left = self
            .copies_left
            .get(id)
            .is_some_and(|places| places.contains(&place));
        let removed = self
            .copies_removed
            .get(id)
            .is_some_and(|places| places.iter().any(|(gone, _)| *gone == place));
        left && !removed
    }

    /// The tenant's KEKs; none known gives the empty set.
    pub fn tenant(&self, tenant: &TenantName) -> TenantKeys {
        self.tenants.get(tenant).cloned().unwrap_or_default()
    }

    /// The tenant whose KEK `kek` is.
    pub fn owner_of(&self, kek: &KeyId) -> Option<TenantName> {
        self.tenants
            .iter()
            .find(|(_, keys)| keys.created.contains(kek))
            .map(|(tenant, _)| *tenant)
    }
}

/// Why a KEK could not wrap or unwrap.
#[derive(Debug)]
#[non_exhaustive]
pub enum WrapError {
    /// The tenant has no KEK (`tenant_key_missing`).
    NoKey(TenantName),
    /// The KEK's escrow is not confirmed (`escrow_missing`).
    EscrowMissing(TenantName),
    /// The KEK was destroyed (`key_destroyed`).
    Destroyed,
    /// The KEK could not be read, or did not unwrap.
    Place(PlaceError),
}

/// Wraps, unwraps and rewraps data keys under tenants' KEKs; the seam for a KMS or an HSM.
/// It never sees a byte of data: retiring a KEK rewraps data keys and re-encrypts nothing.
pub trait KeyWrapping: Send + Sync {
    /// The KEK that wraps the tenant's new data keys now; refused while its escrow is not
    /// confirmed.
    fn current(&self, tenant: &TenantName) -> Result<KeyId, WrapError>;
    /// `key` wrapped under the tenant's KEK `kek`.
    fn wrap(
        &self,
        tenant: &TenantName,
        kek: &KeyId,
        key: &DataKey,
    ) -> Result<[u8; WRAPPED_KEY_BYTES], WrapError>;
    /// The data key `wrapped` under the tenant's KEK `kek`.
    fn unwrap(
        &self,
        tenant: &TenantName,
        kek: &KeyId,
        wrapped: &[u8; WRAPPED_KEY_BYTES],
    ) -> Result<DataKey, WrapError>;
    /// `wrapped` under `from`, wrapped again under `to`; the data key is never written.
    fn rewrap(
        &self,
        tenant: &TenantName,
        keks: (&KeyId, &KeyId),
        wrapped: &[u8; WRAPPED_KEY_BYTES],
    ) -> Result<[u8; WRAPPED_KEY_BYTES], WrapError> {
        let key = self.unwrap(tenant, keks.0, wrapped)?;
        self.wrap(tenant, keks.1, &key)
    }
}

/// The KEK files in the home, with the ledger's word on each.
pub struct LocalKeks {
    home: PathBuf,
    state: LedgerState,
}

impl LocalKeks {
    /// The KEKs of `home`, as the ledger lines `lines` tell them.
    pub fn new(home: &Path, lines: &[LedgerLine]) -> LocalKeks {
        LocalKeks {
            home: home.to_path_buf(),
            state: LedgerState::of(lines),
        }
    }

    /// The ledger's state these KEKs were read with.
    pub fn state(&self) -> &LedgerState {
        &self.state
    }

    fn load(&self, tenant: &TenantName, kek: &KeyId) -> Result<SealKey, WrapError> {
        if self.state.tenant(tenant).destroyed.contains_key(kek) {
            return Err(WrapError::Destroyed);
        }
        let path = kek_path(&self.home, tenant, kek);
        let key = SealKey::load(&path, PlaceLocation::Remote).map_err(WrapError::Place)?;
        if key.id() != *kek {
            return Err(WrapError::Place(PlaceError::Sealing(SealFault::WrongKey)));
        }
        Ok(key)
    }
}

impl KeyWrapping for LocalKeks {
    fn current(&self, tenant: &TenantName) -> Result<KeyId, WrapError> {
        let keys = self.state.tenant(tenant);
        let current = keys.current().ok_or(WrapError::NoKey(*tenant))?;
        if !keys.escrowed.contains(&current) {
            return Err(WrapError::EscrowMissing(*tenant));
        }
        Ok(current)
    }

    fn wrap(
        &self,
        tenant: &TenantName,
        kek: &KeyId,
        key: &DataKey,
    ) -> Result<[u8; WRAPPED_KEY_BYTES], WrapError> {
        let kek = self.load(tenant, kek)?;
        wrap_data_key(&kek, key).map_err(WrapError::Place)
    }

    fn unwrap(
        &self,
        tenant: &TenantName,
        kek: &KeyId,
        wrapped: &[u8; WRAPPED_KEY_BYTES],
    ) -> Result<DataKey, WrapError> {
        let kek = self.load(tenant, kek)?;
        unwrap_data_key(&kek, wrapped).map_err(WrapError::Place)
    }
}

/// The folder of a tenant's KEK files.
pub fn tenant_folder(home: &Path, tenant: &TenantName) -> PathBuf {
    home.join(TENANT_KEYS_FOLDER).join(tenant.as_str())
}

/// The file of the tenant's KEK `kek`.
pub fn kek_path(home: &Path, tenant: &TenantName, kek: &KeyId) -> PathBuf {
    tenant_folder(home, tenant).join(format!("{}.key", to_hex(kek)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenant_names_are_checked() {
        assert_eq!(TenantName::new("office-2").unwrap().as_str(), "office-2");
        assert!(TenantName::archive().is_archive());
        for bad in ["", "Office", "-a", "a b", "a/b", &"a".repeat(65)] {
            assert!(TenantName::new(bad).is_none(), "{bad:?}");
        }
        assert!(TenantName::new(&"a".repeat(64)).is_some());
    }
}
