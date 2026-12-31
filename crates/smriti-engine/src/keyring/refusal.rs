//! Why a key of the key ring was refused, with a stable code for messages and scripts.

use std::{fmt, io};

use smriti_core::ObjectId;
use smriti_store::{PlaceError, SealFault};

use super::tenant::{TenantName, WrapError};

/// Why the key ring refused.
#[derive(Debug)]
#[non_exhaustive]
pub enum KeyError {
    /// A `tenant` label whose value is not a tenant's name (`tenant_invalid`).
    TenantInvalid(String),
    /// The tenant has no key-encryption key (`tenant_key_missing`).
    NoTenantKey(TenantName),
    /// The tenant's current KEK has no confirmed escrow: intake for it is refused
    /// (`escrow_missing`).
    EscrowMissing(TenantName),
    /// The object's data key is wrapped for another tenant (`tenant_mismatch`).
    TenantMismatch {
        /// The object.
        object: ObjectId,
        /// The tenant its data key belongs to.
        holder: TenantName,
    },
    /// The archive still holds a copy the removal has not taken (`object_still_held`).
    StillHeld(ObjectId),
    /// The archive's own KEK is never destroyed: it seals the bookkeeping (`archive_key_kept`).
    ArchiveKeyKept,
    /// The object has no data key in the home (`no_data_key`).
    NoDataKey(ObjectId),
    /// The key was destroyed (`key_destroyed`).
    Destroyed,
    /// An escrow bundle named for destruction holds another key (`escrow_mismatch`).
    EscrowMismatch,
    /// A key file, a bundle or an entry could not be used (`key_unreadable` and the codes of
    /// [`SealFault`]).
    Place(PlaceError),
    /// The home failed (`home`).
    Home {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
}

impl KeyError {
    /// The stable code.
    pub fn code(&self) -> &'static str {
        match self {
            KeyError::TenantInvalid(_) => "tenant_invalid",
            KeyError::NoTenantKey(_) => "tenant_key_missing",
            KeyError::EscrowMissing(_) => "escrow_missing",
            KeyError::TenantMismatch { .. } => "tenant_mismatch",
            KeyError::StillHeld(_) => "object_still_held",
            KeyError::ArchiveKeyKept => "archive_key_kept",
            KeyError::NoDataKey(_) => "no_data_key",
            KeyError::Destroyed => "key_destroyed",
            KeyError::EscrowMismatch => "escrow_mismatch",
            KeyError::Place(PlaceError::Sealing(fault)) => fault.code(),
            KeyError::Place(_) => "key_unreadable",
            KeyError::Home { .. } => "home",
        }
    }

    /// The error of the home doing `operation`.
    pub fn home(operation: &'static str) -> impl FnOnce(io::Error) -> KeyError {
        move |error| KeyError::Home { operation, error }
    }

    /// The place error a sealed place reports for it.
    pub fn place_error(self) -> PlaceError {
        match self {
            KeyError::Place(error) => error,
            KeyError::NoTenantKey(_) | KeyError::EscrowMissing(_) => {
                PlaceError::Sealing(SealFault::EscrowMissing)
            }
            KeyError::Destroyed => PlaceError::Sealing(SealFault::KeyDestroyed),
            KeyError::Home { operation, error } => PlaceError::Io { operation, error },
            KeyError::TenantInvalid(_)
            | KeyError::TenantMismatch { .. }
            | KeyError::StillHeld(_)
            | KeyError::ArchiveKeyKept
            | KeyError::NoDataKey(_)
            | KeyError::EscrowMismatch => PlaceError::Internal("a key the ring refused"),
        }
    }
}

impl From<WrapError> for KeyError {
    fn from(error: WrapError) -> KeyError {
        match error {
            WrapError::NoKey(tenant) => KeyError::NoTenantKey(tenant),
            WrapError::EscrowMissing(tenant) => KeyError::EscrowMissing(tenant),
            WrapError::Destroyed => KeyError::Destroyed,
            WrapError::Place(error) => KeyError::Place(error),
        }
    }
}

impl fmt::Display for KeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self {
            KeyError::TenantInvalid(text) => write!(formatter, "{code}: {text:?} names no tenant"),
            KeyError::NoTenantKey(tenant) => write!(
                formatter,
                "{code}: tenant {tenant} has no key; make one with smriti seal-key tenant new"
            ),
            KeyError::EscrowMissing(tenant) => write!(
                formatter,
                "{code}: the key of tenant {tenant} has no confirmed escrow; \
                 smriti seal-key tenant escrow"
            ),
            KeyError::TenantMismatch { holder, .. } => {
                write!(
                    formatter,
                    "{code}: the object's key belongs to tenant {holder}"
                )
            }
            KeyError::StillHeld(_) => write!(
                formatter,
                "{code}: the archive still holds the object; remove it everywhere first"
            ),
            KeyError::Place(error) => write!(formatter, "{code}: {error}"),
            KeyError::Home { operation, error } => {
                write!(formatter, "{code}: {operation}: {error}")
            }
            KeyError::ArchiveKeyKept
            | KeyError::NoDataKey(_)
            | KeyError::Destroyed
            | KeyError::EscrowMismatch => formatter.write_str(code),
        }
    }
}

impl std::error::Error for KeyError {}
