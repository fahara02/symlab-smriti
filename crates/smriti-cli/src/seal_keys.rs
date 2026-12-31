//! `smriti seal-key`: the keys of sealed places. `tenant` makes, escrows, rewraps and lists the
//! tenants' key-encryption keys and `shred` destroys keys (see `tenant_keys`). For a place's
//! own old key: `new` makes a key file, `escrow` seals it under a passphrase into a bundle kept
//! apart, `restore` writes the key file again from its bundle, `check` proves a key file and a
//! bundle hold the same key. `ledger` shows the key ledger in the home folder. A passphrase is
//! read from the environment variable named by `--passphrase-env`, else from one line of
//! standard input: never from the command line, and never printed. `new` and `escrow` take the
//! home lock and record their event in the ledger.

use std::io::BufRead;
use std::path::{Path, PathBuf};

use clap::{Args as ClapArgs, Subcommand};
use serde_json::{Value, json};
use smriti_engine::{
    HostClock, KeyEvent, LedgerLine, SystemHostClock, append_key_event, read_key_ledger,
};
use smriti_store::{Passphrase, PlaceError, PlaceLocation, SealKey, to_hex};

use crate::config::{self, Loaded};
use crate::lock::HomeLock;
use crate::out::{self, CliError, EXIT_OK, ErrorClass};

/// `seal-key <action>`.
#[derive(Clone, Debug, PartialEq, Eq, Subcommand)]
pub enum SealKeySub {
    /// Make a new key file (never over a file) and record it in the key ledger.
    New {
        /// Where to write the key file: outside every place.
        file: PathBuf,
    },
    /// Write an escrow bundle (the key sealed under a passphrase) and record it in the ledger.
    Escrow {
        /// The key file.
        keyfile: PathBuf,
        /// Where to write the bundle: outside every place, apart from the key file.
        bundle: PathBuf,
        #[command(flatten)]
        passphrase: PassphraseFrom,
    },
    /// Write the key file again from its escrow bundle and passphrase (never over a file).
    Restore {
        /// The escrow bundle.
        bundle: PathBuf,
        /// Where to write the key file.
        keyfile: PathBuf,
        #[command(flatten)]
        passphrase: PassphraseFrom,
    },
    /// Prove that a key file and an escrow bundle hold the same key; writes nothing.
    Check {
        /// The key file.
        keyfile: PathBuf,
        /// The escrow bundle.
        bundle: PathBuf,
        #[command(flatten)]
        passphrase: PassphraseFrom,
    },
    /// The key ledger: every key made, escrowed, sealing a place, rewrapped, retired or
    /// destroyed.
    Ledger,
    /// Tenants' key-encryption keys: make, escrow, rewrap, list.
    #[command(subcommand)]
    Tenant(crate::tenant_keys::TenantSub),
    /// Destroy an object's data key or a tenant's keys (crypto-shredding); needs --approve.
    Shred(crate::tenant_keys::ShredArgs),
    /// Rebuild the home's data keys of a tenant from a KEK's escrow bundle and the key shelves
    /// of the places that answer (one is enough).
    Recover {
        /// The tenant.
        tenant: String,
        /// The escrow bundle of one of its KEKs.
        bundle: PathBuf,
        #[command(flatten)]
        passphrase: PassphraseFrom,
    },
    /// Write every data key to the key shelf of every online place under its current KEK.
    Shelve,
}

/// Where the passphrase comes from.
#[derive(Clone, Debug, PartialEq, Eq, ClapArgs)]
pub struct PassphraseFrom {
    /// Read the passphrase from this environment variable; without it, from one line of
    /// standard input. Never given on the command line.
    #[arg(long = "passphrase-env", value_name = "NAME")]
    env: Option<String>,
}

/// Runs one `seal-key` action with the configuration at `config` where it needs one.
pub fn run(action: &SealKeySub, config: &Path, json: bool) -> Result<u8, CliError> {
    match action {
        SealKeySub::New { file } => new_key(&config::load(config)?, file),
        SealKeySub::Escrow {
            keyfile,
            bundle,
            passphrase,
        } => escrow(&config::load(config)?, keyfile, bundle, passphrase),
        SealKeySub::Restore {
            bundle,
            keyfile,
            passphrase,
        } => restore(bundle, keyfile, passphrase),
        SealKeySub::Check {
            keyfile,
            bundle,
            passphrase,
        } => check(keyfile, bundle, passphrase),
        SealKeySub::Ledger => ledger(&config::load(config)?, json),
        SealKeySub::Tenant(action) => crate::tenant_keys::tenant(&config::load(config)?, action),
        SealKeySub::Shred(shred) => crate::tenant_keys::shred(&config::load(config)?, shred),
        SealKeySub::Recover {
            tenant,
            bundle,
            passphrase,
        } => crate::tenant_keys::recover(&config::load(config)?, tenant, bundle, passphrase),
        SealKeySub::Shelve => crate::tenant_keys::shelve(&config::load(config)?),
    }
}

/// The error of a key or bundle: a refusal of sealing in its own class, the rest storage.
pub(crate) fn seal_error(doing: &'static str) -> impl FnOnce(PlaceError) -> CliError {
    move |error| {
        let class = if matches!(error, PlaceError::Sealing(_)) {
            ErrorClass::Seal
        } else {
            ErrorClass::Storage
        };
        CliError::of(class, format!("{doing}: {error}."))
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemHostClock::new().now_ms()
}

fn load_key(file: &Path) -> Result<SealKey, CliError> {
    SealKey::load(file, PlaceLocation::Remote).map_err(seal_error("read the key file"))
}

/// The passphrase from the environment variable named, or from one line of standard input.
pub(crate) fn read_passphrase(from: &PassphraseFrom) -> Result<Passphrase, CliError> {
    let text = match &from.env {
        Some(name) => std::env::var(name).map_err(|_error| {
            CliError::failed(format!(
                "the environment variable {name} holds no passphrase"
            ))
        })?,
        None => {
            let mut line = String::new();
            let _count = std::io::stdin()
                .lock()
                .read_line(&mut line)
                .map_err(|error| {
                    CliError::failed(format!("cannot read the passphrase: {error}"))
                })?;
            line
        }
    };
    Passphrase::new(text).map_err(seal_error("read the passphrase"))
}

/// `seal-key new <file>`.
fn new_key(loaded: &Loaded, file: &Path) -> Result<u8, CliError> {
    let home = &loaded.engine.home;
    let lock = HomeLock::take(home)?;
    smriti_store::write_new_key_file(file).map_err(seal_error("make the key file"))?;
    let key = load_key(file)?;
    let event = KeyEvent::Created(key.id());
    let line = append_key_event(home, now_ms(), event).map_err(CliError::engine("record it"))?;
    drop(lock);
    out::line(&format!(
        "key {} written to {} (ledger line {}); escrow it next: smriti seal-key escrow",
        to_hex(&key.id()),
        file.display(),
        line.seq
    ));
    Ok(EXIT_OK)
}

/// `seal-key escrow <keyfile> <bundle>`.
fn escrow(
    loaded: &Loaded,
    keyfile: &Path,
    bundle: &Path,
    from: &PassphraseFrom,
) -> Result<u8, CliError> {
    let home = &loaded.engine.home;
    let key = load_key(keyfile)?;
    let passphrase = read_passphrase(from)?;
    let lock = HomeLock::take(home)?;
    let sha256 = smriti_store::write_escrow(&key, &passphrase, bundle)
        .map_err(seal_error("write the escrow bundle"))?;
    let event = KeyEvent::Escrowed {
        key: key.id(),
        bundle: sha256,
    };
    let line = append_key_event(home, now_ms(), event).map_err(CliError::engine("record it"))?;
    drop(lock);
    out::line(&format!(
        "key {} escrowed in {} (sha256 {}, ledger line {})",
        to_hex(&key.id()),
        bundle.display(),
        to_hex(&sha256),
        line.seq
    ));
    Ok(EXIT_OK)
}

/// `seal-key restore <bundle> <keyfile>`.
fn restore(bundle: &Path, keyfile: &Path, from: &PassphraseFrom) -> Result<u8, CliError> {
    let passphrase = read_passphrase(from)?;
    let key = smriti_store::restore_key_file(bundle, &passphrase, keyfile)
        .map_err(seal_error("restore the key"))?;
    let id = to_hex(&key.id());
    out::line(&format!("key {id} restored to {}", keyfile.display()));
    Ok(EXIT_OK)
}

/// `seal-key check <keyfile> <bundle>`.
fn check(keyfile: &Path, bundle: &Path, from: &PassphraseFrom) -> Result<u8, CliError> {
    let key = load_key(keyfile)?;
    let passphrase = read_passphrase(from)?;
    let kept = smriti_store::open_escrow(bundle, &passphrase)
        .map_err(seal_error("open the escrow bundle"))?;
    if kept != key {
        let mismatch = PlaceError::Sealing(smriti_store::SealFault::EscrowMismatch);
        return Err(seal_error("compare the key and the bundle")(mismatch));
    }
    let id = to_hex(&key.id());
    out::line(&format!(
        "the key file and the bundle hold the same key {id}"
    ));
    Ok(EXIT_OK)
}

/// `seal-key ledger`.
fn ledger(loaded: &Loaded, json: bool) -> Result<u8, CliError> {
    let lines = read_key_ledger(&loaded.engine.home).map_err(CliError::engine("read it"))?;
    if json {
        let all: Vec<Value> = lines.iter().map(|line| line_json(loaded, line)).collect();
        out::json(&Value::Array(all));
        return Ok(EXIT_OK);
    }
    if lines.is_empty() {
        out::line("no key events");
    }
    for line in &lines {
        out::line(&line_text(loaded, line));
    }
    Ok(EXIT_OK)
}

/// The event's name, key, and its other field in words.
fn words(loaded: &Loaded, event: &KeyEvent) -> (&'static str, String, Option<String>) {
    match event {
        KeyEvent::Created(key) => ("created", to_hex(key), None),
        KeyEvent::Escrowed { key, bundle } => ("escrowed", to_hex(key), Some(to_hex(bundle))),
        KeyEvent::Sealed { key, place } => ("sealed", to_hex(key), Some(loaded.place_name(*place))),
        KeyEvent::Retired(key) => ("retired", to_hex(key), None),
        KeyEvent::Shredded(key) => ("shredded", to_hex(key), None),
        KeyEvent::TenantKeyCreated { tenant, kek } => {
            ("tenant-key-created", to_hex(kek), Some(tenant.to_string()))
        }
        KeyEvent::Rewrapped {
            tenant, from, to, ..
        } => (
            "rewrapped",
            to_hex(from),
            Some(format!("{tenant} {}", to_hex(to))),
        ),
        KeyEvent::TenantKeyDestroyed { tenant, kek } => (
            "tenant-key-destroyed",
            to_hex(kek),
            Some(tenant.to_string()),
        ),
        KeyEvent::DataKeyDestroyed { key, object } => {
            ("data-key-destroyed", to_hex(key), Some(to_hex(object)))
        }
        KeyEvent::KeyCopyLeft { .. }
        | KeyEvent::KeyCopyRemoved { .. }
        | KeyEvent::KeyCopyUnconfigured { .. }
        | KeyEvent::CopyUnconfigured { .. }
        | KeyEvent::ConfiguredOnly { .. }
        | KeyEvent::PlacesTracked
        | KeyEvent::ShelfPlace { .. } => place_words(loaded, event),
        _ => ("other", String::new(), None),
    }
}

/// The words of the events of shelves and copies at places.
fn place_words(loaded: &Loaded, event: &KeyEvent) -> (&'static str, String, Option<String>) {
    let name = |place: &smriti_core::PlaceId| Some(loaded.place_name(*place));
    match event {
        KeyEvent::KeyCopyLeft { key, place } => ("key-copy-left", to_hex(key), name(place)),
        KeyEvent::KeyCopyRemoved { key, place } => ("key-copy-removed", to_hex(key), name(place)),
        KeyEvent::KeyCopyUnconfigured { key, place } => {
            ("key-copy-unconfigured", to_hex(key), name(place))
        }
        KeyEvent::CopyUnconfigured { key, place } => {
            ("copy-unconfigured", to_hex(key), name(place))
        }
        KeyEvent::ConfiguredOnly { key } => ("configured-only", to_hex(key), None),
        KeyEvent::PlacesTracked => ("places-tracked", String::new(), None),
        KeyEvent::ShelfPlace { place } => ("shelf-place", String::new(), name(place)),
        KeyEvent::Created(_)
        | KeyEvent::Escrowed { .. }
        | KeyEvent::Sealed { .. }
        | KeyEvent::Retired(_)
        | KeyEvent::Shredded(_)
        | KeyEvent::TenantKeyCreated { .. }
        | KeyEvent::Rewrapped { .. }
        | KeyEvent::TenantKeyDestroyed { .. }
        | KeyEvent::DataKeyDestroyed { .. } => ("other", String::new(), None),
        _ => ("other", String::new(), None),
    }
}

fn line_text(loaded: &Loaded, line: &LedgerLine) -> String {
    let (name, key, other) = words(loaded, &line.event);
    let other = other.map(|text| format!(" {text}")).unwrap_or_default();
    format!("{} {} {name} {key}{other}", line.seq, line.at_ms)
}

fn line_json(loaded: &Loaded, line: &LedgerLine) -> Value {
    let (name, key, _other) = words(loaded, &line.event);
    let mut fields = serde_json::Map::new();
    let _old = fields.insert("seq".to_owned(), json!(line.seq));
    let _old = fields.insert("at_ms".to_owned(), json!(line.at_ms));
    let _old = fields.insert("event".to_owned(), json!(name));
    let _old = fields.insert("key".to_owned(), json!(key));
    let extra = match &line.event {
        KeyEvent::Escrowed { bundle, .. } => Some(("bundle_sha256", to_hex(bundle))),
        KeyEvent::Sealed { place, .. }
        | KeyEvent::KeyCopyLeft { place, .. }
        | KeyEvent::KeyCopyRemoved { place, .. }
        | KeyEvent::KeyCopyUnconfigured { place, .. }
        | KeyEvent::CopyUnconfigured { place, .. }
        | KeyEvent::ShelfPlace { place } => Some(("place", loaded.place_name(*place))),
        KeyEvent::TenantKeyCreated { tenant, .. } | KeyEvent::TenantKeyDestroyed { tenant, .. } => {
            Some(("tenant", tenant.to_string()))
        }
        KeyEvent::Rewrapped { to, .. } => Some(("to", to_hex(to))),
        KeyEvent::DataKeyDestroyed { object, .. } => Some(("object", to_hex(object))),
        KeyEvent::Created(_)
        | KeyEvent::Retired(_)
        | KeyEvent::Shredded(_)
        | KeyEvent::ConfiguredOnly { .. }
        | KeyEvent::PlacesTracked => None,
        _ => None,
    };
    if let Some((field, text)) = extra {
        let _old = fields.insert(field.to_owned(), json!(text));
    }
    Value::Object(fields)
}
