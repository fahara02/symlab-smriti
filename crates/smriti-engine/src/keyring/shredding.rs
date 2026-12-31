//! Crypto-shredding with per-object keys: destroying an object's data key, or every KEK of a
//! tenant, so that no copy anywhere opens again, those at places that cannot be reached (an
//! offline disk, a bucket out of reach) included. Each destruction is recorded in the key
//! ledger, and the removal certificate issued afterwards names the keys destroyed. A key is
//! destroyed only once the archive no longer holds the object: its removal everywhere has
//! finished (copies it could not reach are left, and listed as left with their keys destroyed).
//!
//! Overwriting a file is best effort: a disk that keeps old blocks, or a backup of the home,
//! may still hold a wrapped key; with its KEK destroyed (and the KEK's escrow bundles), no
//! wrapped key opens again. That is why destroying a tenant's KEKs is the stronger shredding.

use std::path::{Path, PathBuf};

use smriti_core::{CalendarMs, DestroyedKey, ObjectId, PlaceId, RemovalCause, finished_removal};
use smriti_store::{DataKeyId, Owner};

use super::data_keys;
use super::lifecycle::{ledger_lines, record};
use super::refusal::KeyError;
use super::tenant::{LedgerState, TenantName, kek_path};
use super::{KeyRing, wall_ms};
use crate::engine::Engine;
use crate::error::EngineError;
use crate::key_ledger::{KeyEvent, KeyId, wipe};

/// The keys a certificate names as destroyed for one object.
pub type DestroyedKeys = Vec<DestroyedKey>;

fn wiped(path: &Path) -> Result<(), KeyError> {
    if !path.exists() {
        return Ok(());
    }
    wipe(path).map_err(|error| KeyError::Home {
        operation: "destroy key file",
        error: std::io::Error::other(error.to_string()),
    })
}

/// Destroys the data key of `object` in `home`: its entry and its pointer are overwritten with
/// zeros and removed, then `data-key-destroyed` is recorded. The caller has checked that the
/// archive no longer holds the object.
pub fn destroy_data_key(home: &Path, object: &[u8; 32], at_ms: u64) -> Result<DataKeyId, KeyError> {
    let pointer = data_keys::object_path(home, object);
    let id = data_keys::read_pointer(&pointer)
        .map_err(KeyError::home("read data key"))?
        .ok_or(KeyError::NoDataKey(ObjectId(*object)))?;
    wiped(&data_keys::entry_path(home, &id))?;
    wiped(&pointer)?;
    wiped(&data_keys::copies_path(home, object))?;
    let event = KeyEvent::DataKeyDestroyed {
        key: id.0,
        object: *object,
    };
    let _seq = record(home, at_ms, event)?;
    Ok(id)
}

/// Destroys every KEK of `tenant` in `home` and the escrow bundles named (each must hold one
/// of the tenant's KEKs, or nothing is destroyed), then records `tenant-key-destroyed` for
/// each. The archive's own KEK is never destroyed. The KEKs come back.
pub fn destroy_tenant_keys(
    home: &Path,
    tenant: &TenantName,
    bundles: &[PathBuf],
    at_ms: u64,
) -> Result<Vec<KeyId>, KeyError> {
    if tenant.is_archive() {
        return Err(KeyError::ArchiveKeyKept);
    }
    let keys = LedgerState::of(&ledger_lines(home)?).tenant(tenant);
    let alive: Vec<KeyId> = keys
        .created
        .iter()
        .filter(|kek| !keys.destroyed.contains_key(*kek))
        .copied()
        .collect();
    if alive.is_empty() {
        return Err(KeyError::NoTenantKey(*tenant));
    }
    for bundle in bundles {
        let named = smriti_store::escrow_key_id(bundle).map_err(KeyError::Place)?;
        if !keys.created.contains(&named) {
            return Err(KeyError::EscrowMismatch);
        }
    }
    for bundle in bundles {
        wiped(bundle)?;
    }
    for kek in &alive {
        wiped(&kek_path(home, tenant, kek))?;
        let event = KeyEvent::TenantKeyDestroyed {
            tenant: *tenant,
            kek: *kek,
        };
        let _seq = record(home, at_ms, event)?;
    }
    Ok(alive)
}

/// The keys of `object` the ledger records as destroyed: its data key, and the destroyed KEKs
/// of the tenant its data key belonged to; sorted.
pub(crate) fn destroyed_for(ring: &KeyRing, object: &[u8; 32]) -> Result<DestroyedKeys, KeyError> {
    let state = ring.ledger_state()?;
    let mut keys: DestroyedKeys = state
        .destroyed_data
        .iter()
        .filter(|(_, (owner, _))| owner == object)
        .flat_map(|(id, (_, at))| {
            let data = DestroyedKey::DataKey {
                id: *id,
                at: CalendarMs(*at),
            };
            std::iter::once(data).chain(copies_of(&state, id))
        })
        .collect();
    let tenant = ring.entry_of(object)?.map(|entry| entry.tenant);
    if let Some(tenant) = tenant {
        let destroyed = state.tenant(&tenant).destroyed;
        keys.extend(destroyed.iter().map(|(id, at)| DestroyedKey::TenantKey {
            id: *id,
            at: CalendarMs(*at),
        }));
    }
    keys.sort();
    Ok(keys)
}

/// What the ledger says of the copies of destroyed data key `id`: shelves left, shelves
/// cleaned when their place came back, places no longer configured, and whether only the
/// configured places are known.
fn copies_of(state: &LedgerState, id: &[u8; 16]) -> Vec<DestroyedKey> {
    let list = |map: &std::collections::BTreeMap<[u8; 16], Vec<PlaceId>>| {
        map.get(id).cloned().unwrap_or_default()
    };
    let id = *id;
    let mut keys: Vec<DestroyedKey> = list(&state.copies_left)
        .into_iter()
        .map(|place| DestroyedKey::KeyCopyLeft { id, place })
        .collect();
    let removed = state.copies_removed.get(&id).cloned().unwrap_or_default();
    keys.extend(
        removed
            .into_iter()
            .map(|(place, at)| DestroyedKey::KeyCopyRemoved {
                id,
                place,
                at: CalendarMs(at),
            }),
    );
    let shelves = list(&state.keys_unconfigured).into_iter();
    keys.extend(shelves.map(|place| DestroyedKey::KeyCopyMayBeLeft { id, place }));
    let copies = list(&state.copies_unconfigured).into_iter();
    keys.extend(copies.map(|place| DestroyedKey::CopyMayBeLeft { place }));
    if state.configured_only.contains(&id) {
        keys.push(DestroyedKey::ConfiguredPlacesOnly);
    }
    keys
}

impl Engine {
    /// True when the archive no longer holds `object`: it never held it, or its removal
    /// everywhere has finished (certified or not, and no copy came back since).
    fn let_go(&self, object: ObjectId) -> Result<bool, EngineError> {
        let Some(record) = self.record(object)? else {
            return Ok(true);
        };
        let removed = |places: &[smriti_core::PlaceId]| {
            places
                .iter()
                .all(|place| record.copy_at(*place) == Some(smriti_core::CopyState::Removed))
        };
        if let Some(body) = finished_removal(&record, CalendarMs(0), None) {
            return Ok(body.cause == RemovalCause::EndOfRetention);
        }
        let certified = record
            .governance
            .certificates
            .last()
            .map(|issued| &issued.body);
        Ok(record.governance.authorization.is_none()
            && certified.is_some_and(|body| {
                body.cause == RemovalCause::EndOfRetention && removed(&body.removed_from)
            }))
    }

    /// Destroys the data key of `object` (crypto-shredding of one object): refused while the
    /// archive still holds it (`object_still_held`). Every copy, reachable or not, can then
    /// never be opened; certificates issued afterwards name the key.
    pub fn shred_object_key(&mut self, object: ObjectId) -> Result<DataKeyId, EngineError> {
        if !self.let_go(object)? {
            return Err(EngineError::Keys(KeyError::StillHeld(object)));
        }
        let entry = self.keys.entry_of(&object.0).map_err(EngineError::Keys)?;
        let entry = entry.ok_or(EngineError::Keys(KeyError::NoDataKey(object)))?;
        let mut events: Vec<KeyEvent> = self
            .unshelve(&entry.id)
            .into_iter()
            .map(|place| KeyEvent::KeyCopyLeft {
                key: entry.id.0,
                place,
            })
            .collect();
        events.extend(self.unconfigured(&entry).map_err(EngineError::Keys)?);
        let at_ms = wall_ms();
        let home = self.keys.home();
        let id = destroy_data_key(home, &object.0, at_ms).map_err(EngineError::Keys)?;
        for event in events {
            let _seq = record(home, at_ms, event).map_err(EngineError::Keys)?;
        }
        self.keys.forget();
        Ok(id)
    }

    /// What the home knows of `entry`'s key and copies at places no longer configured: shelves
    /// the ledger records there, sealed copies the home recorded there, and whether the record
    /// of places began only after the key was made.
    fn unconfigured(&self, entry: &super::Entry) -> Result<Vec<KeyEvent>, KeyError> {
        let configured: std::collections::BTreeSet<PlaceId> =
            self.spots.iter().map(|spot| spot.spec.id).collect();
        let state = self.keys.ledger_state()?;
        let key = entry.id.0;
        let mut events: Vec<KeyEvent> = state
            .shelf_places
            .iter()
            .filter(|place| !configured.contains(place))
            .map(|place| KeyEvent::KeyCopyUnconfigured { key, place: *place })
            .collect();
        let mut copies: Vec<PlaceId> = match entry.owner {
            Owner::Object(object) => self.keys.copy_digests(&object)?,
            Owner::Archive => Vec::new(),
        }
        .into_iter()
        .map(|(place, _digest)| PlaceId(place))
        .filter(|place| !configured.contains(place))
        .collect();
        copies.sort();
        copies.dedup();
        events.extend(
            copies
                .into_iter()
                .map(|place| KeyEvent::CopyUnconfigured { key, place }),
        );
        if state
            .tracked_since
            .is_none_or(|since| entry.created_ms < since)
        {
            events.push(KeyEvent::ConfiguredOnly { key });
        }
        Ok(events)
    }

    /// Destroys every KEK of `tenant` and the escrow bundles named (crypto-shredding of a
    /// tenant): refused while the archive still holds any object whose data key is the
    /// tenant's, and for the archive's own tenant.
    pub fn shred_tenant_keys(
        &mut self,
        tenant: &TenantName,
        bundles: &[PathBuf],
    ) -> Result<Vec<KeyId>, EngineError> {
        if tenant.is_archive() {
            return Err(EngineError::Keys(KeyError::ArchiveKeyKept));
        }
        let entries = data_keys::all_entries(self.keys.home())
            .map_err(|error| EngineError::Keys(KeyError::home("list data keys")(error)))?;
        for entry in entries.iter().filter(|entry| entry.tenant == *tenant) {
            if let Owner::Object(object) = entry.owner
                && !self.let_go(ObjectId(object))?
            {
                return Err(EngineError::Keys(KeyError::StillHeld(ObjectId(object))));
            }
        }
        let keks = destroy_tenant_keys(self.keys.home(), tenant, bundles, wall_ms())
            .map_err(EngineError::Keys)?;
        self.keys.forget();
        Ok(keks)
    }

    /// The keys of `object` destroyed so far, as its certificate names them.
    pub fn keys_destroyed(&self, object: ObjectId) -> Result<DestroyedKeys, EngineError> {
        destroyed_for(&self.keys, &object.0).map_err(EngineError::Keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-ENGINE-027
    #[test]
    fn a_key_made_before_places_were_tracked_covers_configured_places_only() {
        let mut state = LedgerState::default();
        let id = [1; 16];
        assert!(copies_of(&state, &id).is_empty());
        let _new = state.configured_only.insert(id);
        let _old = state.copies_unconfigured.insert(id, vec![PlaceId([2; 16])]);
        let named = copies_of(&state, &id);
        assert!(named.contains(&DestroyedKey::ConfiguredPlacesOnly));
        assert!(named.contains(&DestroyedKey::CopyMayBeLeft {
            place: PlaceId([2; 16])
        }));
    }
}
