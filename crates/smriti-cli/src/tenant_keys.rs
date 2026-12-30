//! `smriti seal-key tenant` and `smriti seal-key shred`: tenants' key-encryption keys (KEKs)
//! and crypto-shredding. `tenant new <name>` makes a KEK in the home; `tenant escrow <name>
//! <bundle>` seals it under a passphrase into a bundle to keep offline, opens the bundle again,
//! and only then records the escrow, which intake for the tenant waits for; `tenant rewrap
//! <name>` rewraps the tenant's data keys under its newest KEK and retires the older ones;
//! `tenant list` shows each tenant's KEKs. `shred --object <id>` or `shred --tenant <name>`
//! destroys keys for ever, and does nothing without `--approve`.

use std::path::PathBuf;

use clap::{Args as ClapArgs, Subcommand};
use smriti_engine::{
    EngineError, EscrowRequest, KeyError, KeyRing, LedgerState, RecoverRequest, TenantName,
    escrow_tenant_key, new_tenant_key, recover_tenant, rewrap_tenant,
};
use smriti_store::{EscrowCost, to_hex};

use crate::config::Loaded;
use crate::lock::HomeLock;
use crate::out::{self, CliError, EXIT_OK};
use crate::seal_keys::{PassphraseFrom, now_ms, read_passphrase};
use crate::session;
use crate::show::object_named;

/// `seal-key tenant <action>`.
#[derive(Clone, Debug, PartialEq, Eq, Subcommand)]
pub enum TenantSub {
    /// Make a new key-encryption key for a tenant (`archive` for the archive's own).
    New {
        /// The tenant.
        tenant: String,
    },
    /// Escrow the tenant's current KEK in a bundle to keep offline; intake waits for it.
    Escrow {
        /// The tenant.
        tenant: String,
        /// Where to write the bundle (never over a file).
        bundle: PathBuf,
        #[command(flatten)]
        passphrase: PassphraseFrom,
    },
    /// Rewrap the tenant's data keys under its newest KEK and retire the older ones; no copy
    /// is re-encrypted.
    Rewrap {
        /// The tenant.
        tenant: String,
    },
    /// Every tenant's KEKs: current, escrowed, retired, destroyed.
    List,
}

/// `seal-key shred (--object <id> | --tenant <name>) [--escrow <bundle>]... --approve`.
#[derive(Clone, Debug, PartialEq, Eq, ClapArgs)]
#[command(group(clap::ArgGroup::new("what").required(true).multiple(false)))]
pub struct ShredArgs {
    /// The object whose data key is destroyed (64 hex digits, or a file hashed).
    #[arg(long, group = "what", value_name = "ID")]
    object: Option<String>,
    /// The tenant whose every KEK is destroyed.
    #[arg(long, group = "what", value_name = "NAME")]
    tenant: Option<String>,
    /// An escrow bundle of the tenant's KEK to destroy too; give each one at hand.
    #[arg(long, value_name = "FILE")]
    escrow: Vec<PathBuf>,
    /// Destroy for ever; without it nothing is destroyed.
    #[arg(long)]
    approve: bool,
}

fn tenant_named(text: &str) -> Result<TenantName, CliError> {
    TenantName::new(text).ok_or_else(|| {
        CliError::usage(format!(
            "{text:?} is not a tenant's name: a-z, 0-9, '.', '_', '-', at most 64"
        ))
    })
}

fn key_error(doing: &'static str) -> impl FnOnce(KeyError) -> CliError {
    move |error| CliError::engine(doing)(EngineError::Keys(error))
}

/// Runs one `seal-key tenant` action.
pub fn tenant(loaded: &Loaded, action: &TenantSub) -> Result<u8, CliError> {
    let home = &loaded.engine.home;
    match action {
        TenantSub::New { tenant } => {
            let tenant = tenant_named(tenant)?;
            let lock = HomeLock::take(home)?;
            let kek = new_tenant_key(home, &tenant, now_ms()).map_err(key_error("make the key"))?;
            drop(lock);
            out::line(&format!(
                "key {} made for tenant {tenant}; escrow it next: smriti seal-key tenant escrow",
                to_hex(&kek)
            ));
            Ok(EXIT_OK)
        }
        TenantSub::Escrow {
            tenant,
            bundle,
            passphrase,
        } => escrow(loaded, &tenant_named(tenant)?, bundle, passphrase),
        TenantSub::Rewrap { tenant } => {
            let tenant = tenant_named(tenant)?;
            let lock = HomeLock::take(home)?;
            let done = rewrap_tenant(home, &tenant, now_ms()).map_err(key_error("rewrap"))?;
            drop(lock);
            let count: u64 = done.from.values().sum();
            out::line(&format!(
                "{count} data keys of tenant {tenant} under key {}; {} keys retired",
                to_hex(&done.to),
                done.retired.len()
            ));
            shelve(loaded)
        }
        TenantSub::List => list(loaded),
    }
}

/// `seal-key tenant escrow <tenant> <bundle>`.
fn escrow(
    loaded: &Loaded,
    tenant: &TenantName,
    bundle: &std::path::Path,
    from: &PassphraseFrom,
) -> Result<u8, CliError> {
    let home = &loaded.engine.home;
    let passphrase = read_passphrase(from)?;
    let lock = HomeLock::take(home)?;
    let request = EscrowRequest {
        passphrase: &passphrase,
        bundle,
        cost: EscrowCost::default(),
    };
    let (kek, sha256) =
        escrow_tenant_key(home, tenant, &request, now_ms()).map_err(key_error("escrow"))?;
    drop(lock);
    out::line(&format!(
        "key {} of tenant {tenant} escrowed in {} (sha256 {}), opened again and confirmed; \
         keep the bundle offline and the passphrase apart",
        to_hex(&kek),
        bundle.display(),
        to_hex(&sha256)
    ));
    Ok(EXIT_OK)
}

/// `seal-key tenant list`.
fn list(loaded: &Loaded) -> Result<u8, CliError> {
    let ring = KeyRing::open(&loaded.engine.home).map_err(key_error("read the keys"))?;
    let state: LedgerState = ring.ledger_state().map_err(key_error("read the keys"))?;
    if state.tenants.is_empty() {
        out::line("no tenant keys");
    }
    for (tenant, keys) in &state.tenants {
        let current = keys.current();
        for kek in &keys.created {
            let mut marks = Vec::new();
            if Some(*kek) == current {
                marks.push("current");
            }
            if keys.escrowed.contains(kek) {
                marks.push("escrowed");
            }
            if keys.retired.contains(kek) {
                marks.push("retired");
            }
            if keys.destroyed.contains_key(kek) {
                marks.push("destroyed");
            }
            out::line(&format!("{tenant} {} {}", to_hex(kek), marks.join(" ")));
        }
    }
    Ok(EXIT_OK)
}

/// `seal-key shred`.
pub fn shred(loaded: &Loaded, args: &ShredArgs) -> Result<u8, CliError> {
    if !args.approve {
        return Err(CliError::usage(
            "seal-key shred needs --approve: it destroys keys for ever, and every copy they \
             open, reachable or not, can never be read again",
        ));
    }
    let object = args.object.as_deref().map(object_named).transpose()?;
    let tenant = args.tenant.as_deref().map(tenant_named).transpose()?;
    let mut session = session::open(loaded, false)?;
    let engine = &mut session.engine;
    let said = match (object, tenant) {
        (Some(object), _) => {
            let id = engine
                .shred_object_key(object)
                .map_err(CliError::engine("shred"))?;
            format!("data key {} destroyed", id.as_hex())
        }
        (None, Some(tenant)) => {
            let keks = engine
                .shred_tenant_keys(&tenant, &args.escrow)
                .map_err(CliError::engine("shred"))?;
            let ids: Vec<String> = keks.iter().map(|kek| to_hex(kek)).collect();
            format!("keys of tenant {tenant} destroyed: {}", ids.join(" "))
        }
        (None, None) => return Err(CliError::usage("shred needs --object or --tenant")),
    };
    let _index = session::close(session)?;
    out::line(&format!(
        "{said}; recorded in the key ledger, and named in the removal certificates issued next"
    ));
    Ok(EXIT_OK)
}

/// `seal-key shelve`: every data key on the shelf of every online place, under its current KEK.
pub fn shelve(loaded: &Loaded) -> Result<u8, CliError> {
    let mut session = session::open(loaded, false)?;
    let shelved = session
        .engine
        .reshelve()
        .map_err(CliError::engine("shelve"))?;
    let _index = session::close(session)?;
    out::line(&format!(
        "key shelves: {} items written or kept, {} taken off, {} places failed",
        shelved.written, shelved.removed, shelved.failed
    ));
    Ok(if shelved.failed == 0 {
        EXIT_OK
    } else {
        out::EXIT_PROBLEMS
    })
}

/// `seal-key recover <tenant> <bundle>`.
pub fn recover(
    loaded: &Loaded,
    tenant: &str,
    bundle: &std::path::Path,
    from: &PassphraseFrom,
) -> Result<u8, CliError> {
    let tenant = tenant_named(tenant)?;
    let passphrase = read_passphrase(from)?;
    let home = &loaded.engine.home;
    let lock = HomeLock::take(home)?;
    let request = RecoverRequest {
        tenant,
        bundle,
        passphrase: &passphrase,
        at_ms: now_ms(),
    };
    let done =
        recover_tenant(home, &request, &loaded.engine.places).map_err(key_error("recover"))?;
    drop(lock);
    out::line(&format!(
        "tenant {tenant}: key {} restored; {} data keys written from {} places' shelves",
        to_hex(&done.kek),
        done.restored,
        done.places_read
    ));
    Ok(EXIT_OK)
}
