//! What can go wrong at a place. Every failure is a typed value; nothing panics.

use std::{fmt, io};

use crate::fault::PutStep;
use crate::key::{Key, KeyProblem};

/// Which fsync failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncTarget {
    /// The new file's own data.
    File,
    /// The folder that names the new file.
    Directory,
}

/// A request the place understood and refused by its rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refusal {
    /// The key is held at this place: it cannot be removed while the hold lasts.
    Held,
    /// The removal came at or after its deadline: removal happens only before a hold's end.
    DeadlinePassed,
    /// The table of holds is full; nothing grows past its bound.
    HoldsFull,
    /// The ticket was made by another place.
    ForeignTicket,
    /// The place is read-only to Smriti (an external store): it is never written, held or
    /// removed by this crate.
    ReadOnly,
    /// The store itself locks the object (object lock: a retention period or a legal hold this
    /// running instance did not place): it cannot be removed now.
    LockedAtStore,
    /// This kind of place does not offer the operation as configured (for example a listing of
    /// an external store without a listing address).
    NotOffered,
}

/// Why a clone was refused. A refused clone never falls back to copying.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloneRefusal {
    /// The file system cannot share extents (`EOPNOTSUPP`, `ENOTTY`).
    NotSupported,
    /// Source and destination are on different file systems (`EXDEV`).
    CrossDevice,
    /// The file system refused the request as invalid (`EINVAL`), for example alignment.
    Invalid,
    /// Something already lies at the destination.
    DestinationExists,
    /// The destination is inside the place itself: a view never lives in the store.
    DestinationInsidePlace,
    /// The destination's folder does not exist.
    NoDestinationFolder,
    /// This operating system has no reflink call this crate uses.
    NotOnThisPlatform,
    /// This kind of place cannot clone at all.
    NotByThisPlace,
    /// Another error from the system; its code is in the error.
    Other,
}

/// What a remote store did wrong, or what the client refused to do with it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RemoteFault {
    /// The endpoint or URL is not of the form `http://host[:port][/path]`.
    BadEndpoint,
    /// Only `http://` is built in; `https://` needs a TLS terminator in front (see the docs).
    SchemeNotSupported,
    /// The response could not be read as HTTP/1.1.
    MalformedResponse,
    /// The response's head or body was larger than the configured bound.
    ResponseTooLarge,
    /// The store answered with an error status.
    Status {
        /// The HTTP status.
        status: u16,
        /// The store's error code, when its body named one.
        code: StoreCode,
    },
    /// The store does not refuse a second create of the same name (`If-None-Match: *`): it
    /// could replace an original, so it is refused as a place.
    NoConditionalCreate,
    /// The object answered with a size that differs from the bytes just written.
    SizeMismatch,
}

/// The error codes of an S3-compatible store this crate tells apart. A closed set: every other
/// code is [`StoreCode::Other`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreCode {
    /// `AccessDenied`: also what a store answers when object lock forbids a removal.
    AccessDenied,
    /// `SignatureDoesNotMatch`.
    SignatureDoesNotMatch,
    /// `InvalidAccessKeyId`.
    InvalidAccessKeyId,
    /// `NoSuchBucket`.
    NoSuchBucket,
    /// `NoSuchKey`.
    NoSuchKey,
    /// `PreconditionFailed`.
    PreconditionFailed,
    /// `InvalidRequest`.
    InvalidRequest,
    /// `ObjectLockConfigurationNotFoundError`.
    ObjectLockNotConfigured,
    /// `NoSuchObjectLockConfiguration`.
    NoLockOnObject,
    /// `BucketAlreadyOwnedByYou`.
    BucketAlreadyOwned,
    /// No body, or a code not in this list.
    Other,
}

impl StoreCode {
    /// The code named by an error body's `<Code>`.
    pub fn from_name(name: &str) -> StoreCode {
        match name {
            "AccessDenied" => StoreCode::AccessDenied,
            "SignatureDoesNotMatch" => StoreCode::SignatureDoesNotMatch,
            "InvalidAccessKeyId" => StoreCode::InvalidAccessKeyId,
            "NoSuchBucket" => StoreCode::NoSuchBucket,
            "NoSuchKey" => StoreCode::NoSuchKey,
            "PreconditionFailed" => StoreCode::PreconditionFailed,
            "InvalidRequest" => StoreCode::InvalidRequest,
            "ObjectLockConfigurationNotFoundError" => StoreCode::ObjectLockNotConfigured,
            "NoSuchObjectLockConfiguration" => StoreCode::NoLockOnObject,
            "BucketAlreadyOwnedByYou" => StoreCode::BucketAlreadyOwned,
            _other => StoreCode::Other,
        }
    }
}

/// Why sealing (encryption at a place) failed or was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SealFault {
    /// The key file lies inside the place it would seal: the key must never be on the same
    /// place as what it opens.
    KeyOnSamePlace,
    /// The key file could not be read.
    KeyUnreadable,
    /// The key file is not `smriti-seal-key 1` followed by 64 hexadecimal digits.
    KeyMalformed,
    /// The sealed file does not start with this crate's header.
    NotSealed,
    /// The sealed file was made with another key.
    WrongKey,
    /// A chunk failed authentication: the bytes were changed, cut, reordered or extended.
    Tampered,
    /// The sealed file ends before its last chunk.
    Truncated,
    /// The system gave no random bytes for a nonce.
    NoRandomness,
    /// A sealed place names no escrow bundle, or its bundle is not there.
    EscrowMissing,
    /// The escrow bundle holds another key than the place's.
    EscrowMismatch,
    /// The escrow bundle is not `smriti-seal-escrow 1` and its lines, or asks for a cost out
    /// of bounds.
    EscrowMalformed,
    /// The escrow bundle lies inside the place it would open.
    EscrowOnSamePlace,
    /// The passphrase does not open the escrow bundle, or the bundle was changed.
    WrongPassphrase,
    /// The passphrase is empty, or too short to seal a bundle.
    PassphraseTooShort,
    /// The data key a sealed file names, or the tenant key that wraps it, was destroyed
    /// (crypto-shredded): the file can never be opened again.
    KeyDestroyed,
    /// The data key a sealed file names is not known to this archive's home.
    KeyUnknown,
    /// The place has no data keys to seal a new file with: it only reads old sealed copies.
    NoDataKeys,
}

impl SealFault {
    /// The fault's stable name, for messages and scripts: `escrow_missing`, `wrong_key`, ...
    pub const fn code(self) -> &'static str {
        match self {
            SealFault::KeyOnSamePlace => "key_on_same_place",
            SealFault::KeyUnreadable => "key_unreadable",
            SealFault::KeyMalformed => "key_malformed",
            SealFault::NotSealed => "not_sealed",
            SealFault::WrongKey => "wrong_key",
            SealFault::Tampered => "tampered",
            SealFault::Truncated => "truncated",
            SealFault::NoRandomness => "no_randomness",
            SealFault::EscrowMissing => "escrow_missing",
            SealFault::EscrowMismatch => "escrow_mismatch",
            SealFault::EscrowMalformed => "escrow_malformed",
            SealFault::EscrowOnSamePlace => "escrow_on_same_place",
            SealFault::WrongPassphrase => "wrong_passphrase",
            SealFault::PassphraseTooShort => "passphrase_too_short",
            SealFault::KeyDestroyed => "key_destroyed",
            SealFault::KeyUnknown => "key_unknown",
            SealFault::NoDataKeys => "no_data_keys",
        }
    }
}

/// A failure at a place.
#[derive(Debug)]
#[non_exhaustive]
pub enum PlaceError {
    /// The text given as a key is not one.
    InvalidKey(KeyProblem),
    /// No file at this key.
    NotFound(Key),
    /// A file already exists at this key; it was not replaced. `same_bytes` says whether its
    /// SHA-256 equals that of the bytes offered.
    Exists {
        /// The key.
        key: Key,
        /// Whether the existing file has the offered bytes.
        same_bytes: bool,
    },
    /// An fsync failed: the content is unknown and must be written again from its source. The
    /// temporary file, or the new file if the directory sync failed, was removed if `removed`.
    FsyncFailed {
        /// Which fsync failed.
        target: SyncTarget,
        /// Whether what was written was removed again.
        removed: bool,
    },
    /// The bytes read back after writing differ from the bytes written.
    ReadBackMismatch(Key),
    /// The place refused by its rules.
    Refused(Refusal),
    /// The clone was refused; nothing was copied and nothing is left at the destination.
    CloneRefused {
        /// The reason.
        reason: CloneRefusal,
        /// The system's error code, when there was one.
        os_code: Option<i32>,
    },
    /// A folder holds more entries than the configured bound.
    DirectoryTooLarge {
        /// The bound.
        entries_max: u32,
    },
    /// The injected fault hook stopped the write after this step, as a crash would.
    Crashed {
        /// The last step done.
        after: PutStep,
    },
    /// The folder is not a place: its id file is missing or unreadable.
    NotAPlace,
    /// An input or output error from the system.
    Io {
        /// What was being done.
        operation: &'static str,
        /// The error.
        error: io::Error,
    },
    /// A remote store (S3-compatible or HTTP) answered in a way that is not a success.
    Remote(RemoteFault),
    /// Sealing (encryption at a place) failed or was refused.
    Sealing(SealFault),
    /// A rule of this crate's own code broke (for example a poisoned lock). A bug, reported.
    Internal(&'static str),
}

impl PlaceError {
    /// Wraps a system error with what was being done.
    pub fn io(operation: &'static str) -> impl FnOnce(io::Error) -> PlaceError {
        move |error| PlaceError::Io { operation, error }
    }
}

impl From<KeyProblem> for PlaceError {
    fn from(problem: KeyProblem) -> Self {
        PlaceError::InvalidKey(problem)
    }
}

impl fmt::Display for PlaceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let PlaceError::Io { operation, error } = self {
            return write!(formatter, "{operation}: {error}");
        }
        if let PlaceError::Sealing(fault) = self {
            return write!(formatter, "sealing: {}", fault.code());
        }
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for PlaceError {}
