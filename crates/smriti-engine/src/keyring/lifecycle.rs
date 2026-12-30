//! A tenant's KEK from its making to its retirement: made in the home, escrowed offline (the
//! bundle opened again with the passphrase before the escrow counts as confirmed), and, when a
//! newer KEK is current, its data keys rewrapped under the new one and the old one retired. A
//! rewrap rewrites the small entries in the home only; no copy at any place is touched.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use smriti_store::{
    EscrowCost, Passphrase, PlaceLocation, SealKey, open_escrow, write_escrow_with, write_key_file,
};

use super::data_keys::{self, Entry};
use super::refusal::KeyError;
use super::tenant::{KeyWrapping, LedgerState, LocalKeks, TenantName, kek_path, tenant_folder};
use crate::key_ledger::{KeyEvent, KeyId, LedgerLine, append_key_event, read_key_ledger};

/// The ledger's lines, as the key ring's error.
pub(crate) fn ledger_lines(home: &Path) -> Result<Vec<LedgerLine>, KeyError> {
    read_key_ledger(home).map_err(|error| KeyError::Home {
        operation: "read key ledger",
        error: std::io::Error::other(error.to_string()),
    })
}

/// Appends `event` to the ledger, as the key ring's error.
pub(crate) fn record(home: &Path, at_ms: u64, event: KeyEvent) -> Result<u64, KeyError> {
    append_key_event(home, at_ms, event)
        .map(|line| line.seq)
        .map_err(|error| KeyError::Home {
            operation: "append key ledger",
            error: std::io::Error::other(error.to_string()),
        })
}

/// Makes a new KEK for `tenant` in `home` (create-only, synced, mode 0600 on unix, in a folder
/// only its owner may enter) and records `tenant-key-created`. It wraps nothing until its
/// escrow is confirmed: until then intake for the tenant is refused (`escrow_missing`).
pub fn new_tenant_key(home: &Path, tenant: &TenantName, at_ms: u64) -> Result<KeyId, KeyError> {
    let key = SealKey::random().map_err(KeyError::Place)?;
    let folder = tenant_folder(home, tenant);
    fs::create_dir_all(&folder).map_err(KeyError::home("create tenant key folder"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let owner_only = fs::Permissions::from_mode(0o700);
        fs::set_permissions(&folder, owner_only).map_err(KeyError::home("protect key folder"))?;
    }
    write_key_file(&kek_path(home, tenant, &key.id()), &key).map_err(KeyError::Place)?;
    let event = KeyEvent::TenantKeyCreated {
        tenant: *tenant,
        kek: key.id(),
    };
    let _seq = record(home, at_ms, event)?;
    Ok(key.id())
}

/// Where a tenant's escrow bundle goes, and how it is sealed.
#[derive(Debug)]
pub struct EscrowRequest<'a> {
    /// The passphrase, held apart from the bundle.
    pub passphrase: &'a Passphrase,
    /// Where to write the bundle (create-only); it is then kept offline.
    pub bundle: &'a Path,
    /// What the Argon2id derivation costs.
    pub cost: EscrowCost,
}

/// Escrows the tenant's current KEK: writes the bundle (the KEK sealed by XChaCha20-Poly1305
/// under an Argon2id key from the passphrase, as for a place's key), opens it again with the
/// passphrase and compares, and only then records `escrowed`. The KEK and the bundle's SHA-256
/// come back.
pub fn escrow_tenant_key(
    home: &Path,
    tenant: &TenantName,
    request: &EscrowRequest<'_>,
    at_ms: u64,
) -> Result<(KeyId, [u8; 32]), KeyError> {
    let state = LedgerState::of(&ledger_lines(home)?);
    let kek = state
        .tenant(tenant)
        .current()
        .ok_or(KeyError::NoTenantKey(*tenant))?;
    let key = SealKey::load(&kek_path(home, tenant, &kek), PlaceLocation::Remote)
        .map_err(KeyError::Place)?;
    let sha256 = write_escrow_with(&key, request.passphrase, request.bundle, request.cost)
        .map_err(KeyError::Place)?;
    let back = open_escrow(request.bundle, request.passphrase).map_err(KeyError::Place)?;
    if back != key {
        return Err(KeyError::EscrowMismatch);
    }
    let event = KeyEvent::Escrowed {
        key: kek,
        bundle: sha256,
    };
    let _seq = record(home, at_ms, event)?;
    Ok((kek, sha256))
}

/// What a rewrap did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rewrapped {
    /// The KEK every data key of the tenant is wrapped under now.
    pub to: KeyId,
    /// Data keys rewrapped, by the KEK they were under.
    pub from: BTreeMap<KeyId, u64>,
    /// KEKs retired.
    pub retired: Vec<KeyId>,
}

/// Rewraps every data key of `tenant` that is not under its current KEK, with the KEK files in
/// the home, then records `rewrapped` and `retired` for each older KEK still alive. The current
/// KEK must have a confirmed escrow. Safe to run again after a stop.
pub fn rewrap_tenant(home: &Path, tenant: &TenantName, at_ms: u64) -> Result<Rewrapped, KeyError> {
    let lines = ledger_lines(home)?;
    let local = LocalKeks::new(home, &lines);
    rewrap_tenant_with(home, tenant, &local, at_ms)
}

/// [`rewrap_tenant`] through the host's own KEKs.
pub fn rewrap_tenant_with(
    home: &Path,
    tenant: &TenantName,
    wrapping: &dyn KeyWrapping,
    at_ms: u64,
) -> Result<Rewrapped, KeyError> {
    let state = LedgerState::of(&ledger_lines(home)?);
    let keys = state.tenant(tenant);
    let to = wrapping.current(tenant)?;
    let mut done = Rewrapped {
        to,
        ..Rewrapped::default()
    };
    let entries = data_keys::all_entries(home).map_err(KeyError::home("list data keys"))?;
    for entry in entries
        .iter()
        .filter(|entry| entry.tenant == *tenant && entry.kek != to)
    {
        let wrapped = wrapping.rewrap(tenant, (&entry.kek, &to), &entry.wrapped)?;
        let fresh = Entry {
            kek: to,
            wrapped,
            ..*entry
        };
        data_keys::replace(home, &fresh).map_err(KeyError::home("rewrite data key"))?;
        let count = done.from.entry(entry.kek).or_insert(0);
        *count = count.saturating_add(1);
    }
    for old in keys.others_alive() {
        let count = done.from.get(&old).copied().unwrap_or(0);
        let rewrapped = KeyEvent::Rewrapped {
            tenant: *tenant,
            from: old,
            to,
            count,
        };
        let _seq = record(home, at_ms, rewrapped)?;
        let _seq = record(home, at_ms, KeyEvent::Retired(old))?;
        done.retired.push(old);
    }
    Ok(done)
}
