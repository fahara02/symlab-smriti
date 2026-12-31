//! Keeping the key shelves and recovering from them. The home's data-key store is the primary;
//! every data key is also shelved, wrapped, at each attached place that is not a removable
//! volume, when a sealed copy of its object is written (the bookkeeping's at opening).
//! `Engine::reshelve` fills every shelf again under the current KEKs, after a rewrap or when a
//! place is added, and takes destroyed keys off shelves that are reachable again.
//! `recover_tenant` rebuilds the home's data keys of one tenant from its KEK's escrow bundle
//! and any one surviving place.

use std::fs;
use std::path::Path;

use smriti_core::PlaceId;
use smriti_store::{
    DataKeyId, Owner, Passphrase, Place, open_escrow, sha256_bytes, unwrap_data_key, write_key_file,
};

use super::data_keys::{self, Entry};
use super::lifecycle::{ledger_lines, record};
use super::refusal::KeyError;
use super::shelf;
use super::tenant::{LedgerState, TenantName, kek_path, tenant_folder};
use crate::config::PlaceSpec;
use crate::engine::Engine;
use crate::error::EngineError;
use crate::key_ledger::{KeyEvent, KeyId};

/// The run number recovery opens places with: it asks for no hold.
const RECOVER_INSTANCE: u64 = 0xFFFF_FF01;

/// What a reshelving did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shelved {
    /// Items written (or found already there).
    pub written: u64,
    /// Items taken off: under an older KEK, or of a destroyed data key.
    pub removed: u64,
    /// Places whose shelf failed; filled at the next reshelving.
    pub failed: u64,
}

impl Engine {
    /// The places a shelf is kept at now, with the place underneath any seal: attached, and
    /// not removable volumes.
    pub(crate) fn shelves(&self) -> Vec<(PlaceId, &dyn Place)> {
        self.spots
            .iter()
            .filter(|spot| spot.attached && spot.spec.volume.is_none())
            .filter_map(|spot| Some((spot.spec.id, spot.store.raw()?)))
            .collect()
    }

    /// Shelves the data key of `owner` at every shelf not known to hold it. Best effort: a
    /// shelf that fails is filled by the next reshelving; the copies stand either way.
    pub(crate) fn shelve(&self, owner: Owner) {
        if !self.seals() {
            return;
        }
        let Ok(Some(entry)) = self.keys.entry_for(owner) else {
            return;
        };
        let Ok(file) = self.keys.unwrapped(&entry.id) else {
            return;
        };
        for (place, raw) in self.shelves() {
            if self.keys.is_shelved(&entry, place) {
                continue;
            }
            if shelf::put(raw, &entry, &file.key).is_ok() {
                self.keys.mark_shelved(&entry, place);
                self.keys.note_shelf_place(place);
            }
        }
    }

    /// Writes every data key of the home to every shelf under its current KEK, takes off items
    /// under other KEKs, and takes every destroyed data key off the shelves reachable now.
    pub fn reshelve(&mut self) -> Result<Shelved, EngineError> {
        let keys_error = EngineError::Keys;
        let entries = data_keys::all_entries(self.keys.home())
            .map_err(|error| keys_error(KeyError::home("list data keys")(error)))?;
        let state = self.keys.ledger_state().map_err(keys_error)?;
        let mut done = Shelved::default();
        for entry in &entries {
            let file = self.keys.unwrapped(&entry.id).map_err(keys_error)?;
            for (place, raw) in self.shelves() {
                let put = shelf::put(raw, entry, &file.key);
                if put.is_ok() {
                    self.keys.note_shelf_place(place);
                }
                let removed = put.and_then(|()| shelf::remove(raw, &entry.id, Some(&entry.kek)));
                tally(&mut done, removed, 1);
            }
        }
        for id in state.destroyed_data.keys() {
            for (_place, raw) in self.shelves() {
                tally(&mut done, shelf::remove(raw, &DataKeyId(*id), None), 0);
            }
        }
        Ok(done)
    }

    /// Takes the data key `id` off every shelf it can reach; the places whose shelf it could
    /// not reach (not attached, or failing), which keep a copy.
    pub(crate) fn unshelve(&self, id: &DataKeyId) -> Vec<PlaceId> {
        let mut left = Vec::new();
        for spot in self.spots.iter().filter(|spot| spot.spec.volume.is_none()) {
            let reached = spot.attached
                && spot
                    .store
                    .raw()
                    .is_some_and(|raw| shelf::remove(raw, id, None).is_ok());
            if !reached {
                left.push(spot.spec.id);
            }
        }
        left.sort();
        left
    }
}

impl Engine {
    /// Before `place` is attached and serves any read: takes off its shelf every destroyed
    /// data key the ledger says was left there, and records `key-copy-removed` for each. The
    /// place is not attached when this fails.
    pub(crate) fn clean_returning_shelf(&self, place: PlaceId) -> Result<(), EngineError> {
        if !self.seals() {
            return Ok(());
        }
        let Some(raw) = self
            .spots
            .iter()
            .find(|spot| spot.spec.id == place && spot.spec.volume.is_none())
            .and_then(|spot| spot.store.raw())
        else {
            return Ok(());
        };
        let state = self.keys.ledger_state().map_err(EngineError::Keys)?;
        for id in state.destroyed_data.keys() {
            if !state.copy_still_left(id, place) {
                continue;
            }
            let removed = shelf::remove(raw, &DataKeyId(*id), None);
            let _count = removed.map_err(|error| EngineError::Keys(KeyError::Place(error)))?;
            let event = KeyEvent::KeyCopyRemoved { key: *id, place };
            let _seq =
                record(self.keys.home(), super::wall_ms(), event).map_err(EngineError::Keys)?;
        }
        Ok(())
    }
}

fn tally(done: &mut Shelved, result: Result<u64, smriti_store::PlaceError>, written: u64) {
    match result {
        Ok(removed) => {
            done.written = done.written.saturating_add(written);
            done.removed = done.removed.saturating_add(removed);
        }
        Err(_error) => done.failed = done.failed.saturating_add(1),
    }
}

/// What a recovery needs: the tenant, the escrow bundle of one of its KEKs and its passphrase,
/// and the moment recorded.
#[derive(Debug)]
pub struct RecoverRequest<'a> {
    /// The tenant.
    pub tenant: TenantName,
    /// The escrow bundle.
    pub bundle: &'a Path,
    /// Its passphrase.
    pub passphrase: &'a Passphrase,
    /// The moment, in milliseconds since 1970, of the ledger lines written.
    pub at_ms: u64,
}

/// What a recovery did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recovered {
    /// The KEK the bundle held.
    pub kek: KeyId,
    /// Places whose shelf was read.
    pub places_read: u64,
    /// Data keys written to the home that it did not hold.
    pub restored: u64,
}

/// Rebuilds the home's data keys of `tenant` from the escrow bundle of one of its KEKs and the
/// shelves of the places `places` can open (any one is enough): the KEK file is written again
/// and recorded as created and escrowed if the ledger does not know it, then every shelf item
/// under that KEK whose description names the tenant is written to the home. A data key the
/// ledger records as destroyed is never brought back. Run once per KEK still in use.
pub fn recover_tenant(
    home: &Path,
    request: &RecoverRequest<'_>,
    places: &[PlaceSpec],
) -> Result<Recovered, KeyError> {
    let tenant = &request.tenant;
    let kek = open_escrow(request.bundle, request.passphrase).map_err(KeyError::Place)?;
    restore_kek(home, request, &kek)?;
    let state = LedgerState::of(&ledger_lines(home)?);
    let mut done = Recovered {
        kek: kek.id(),
        ..Recovered::default()
    };
    for spec in places.iter().filter(|spec| spec.volume.is_none()) {
        let Ok(store) = crate::spot::open_store(spec, RECOVER_INSTANCE, false, None) else {
            continue;
        };
        let Some(Ok(items)) = store.raw().map(shelf::read_all) else {
            continue;
        };
        done.places_read = done.places_read.saturating_add(1);
        for item in items.iter().filter(|item| item.kek == kek.id()) {
            let Ok(key) = unwrap_data_key(&kek, &item.wrapped) else {
                continue;
            };
            let entry = shelf::entry_of(item, &key)?;
            let gone = state.destroyed_data.contains_key(&entry.id.0);
            if entry.tenant == *tenant && !gone && restore_entry(home, &entry)? {
                done.restored = done.restored.saturating_add(1);
            }
        }
    }
    if done.places_read == 0 {
        return Err(KeyError::Place(smriti_store::PlaceError::NotAPlace));
    }
    Ok(done)
}

/// Writes the KEK file again and records it, unless the home and the ledger hold it.
fn restore_kek(
    home: &Path,
    request: &RecoverRequest<'_>,
    kek: &smriti_store::SealKey,
) -> Result<(), KeyError> {
    let (tenant, at_ms) = (&request.tenant, request.at_ms);
    let path = kek_path(home, tenant, &kek.id());
    if !path.exists() {
        fs::create_dir_all(tenant_folder(home, tenant))
            .map_err(KeyError::home("create key folder"))?;
        write_key_file(&path, kek).map_err(KeyError::Place)?;
    }
    let state = LedgerState::of(&ledger_lines(home)?);
    let keys = state.tenant(tenant);
    if !keys.created.contains(&kek.id()) {
        let created = KeyEvent::TenantKeyCreated {
            tenant: *tenant,
            kek: kek.id(),
        };
        let _seq = record(home, at_ms, created)?;
    }
    if !keys.escrowed.contains(&kek.id()) {
        let bytes = fs::read(request.bundle).map_err(KeyError::home("read escrow bundle"))?;
        let escrowed = KeyEvent::Escrowed {
            key: kek.id(),
            bundle: sha256_bytes(&bytes),
        };
        let _seq = record(home, at_ms, escrowed)?;
    }
    Ok(())
}

/// Writes `entry` and its pointer to the home unless it holds a data key of that id; true when
/// written.
fn restore_entry(home: &Path, entry: &Entry) -> Result<bool, KeyError> {
    let known = data_keys::read_entry(home, &entry.id).map_err(KeyError::home("read data key"))?;
    if known.is_some() {
        return Ok(false);
    }
    let pointer = match entry.owner {
        Owner::Object(object) => data_keys::object_path(home, &object),
        Owner::Archive => data_keys::archive_path(home),
    };
    data_keys::write_new(home, entry, &pointer).map_err(KeyError::home("write data key"))?;
    Ok(true)
}
