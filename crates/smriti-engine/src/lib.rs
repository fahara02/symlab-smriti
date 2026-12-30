//! # smriti-engine
//!
//! The driver that runs `smriti-core` against real places. The core decides and asks; this
//! crate does what it asks, with [`smriti_store::FolderPlace`] and the native layout of
//! `smriti-layout`, and feeds each answer back as a command:
//!
//! - writes: the core's recipe (temporary file, flush, publish without replacing, folder flush,
//!   read back) is carried out by the folder place's `put_new` when the core asks to publish;
//!   the object's manifest and sidecar follow, as the native layout lays them;
//! - checks and read-backs hash the copy's bytes; damaged copies are copied aside, then removed;
//! - holds are granted by the place on its own monotonic clock; a removal is refused by the
//!   place once the core's last moment has passed;
//! - the journal lies at every place as one create-only file per record;
//! - a merge that stops for a person is reported by [`Engine::open`] as
//!   [`EngineError::Stopped`]; [`conflicts`] lists every disagreement in words, [`preview`]
//!   shows what a choice would do, and [`resolve`] carries it out in the journal files, keeping
//!   every byte, and records who decided, why and when;
//! - the index is a cache: every record, folded from the facts the core commits, kept encoded
//!   in sorted pages on disk with a bounded table in memory and a bounded page cache, and
//!   written to a file on close; [`rebuild_index`] makes it again from the places' journals.
//!
//! - removable volumes are attached when the host says they are mounted: recognised and checked
//!   without writing before anything waits on them runs ([`Engine::attach_volume`]).
//! - an S3-compatible bucket ([`S3Spec`]) is a place that holds sealed copies only: refused
//!   unless sealed ([`S3Refusal`]), opened at start, read through its seal.
//! - a sealed place ([`PlaceSpec::with_tenant_keys`]) holds ciphertext only: each object is
//!   sealed with its own data key, wrapped by its tenant's key in the home's [`KeyRing`]; a
//!   tenant's key needs a confirmed escrow before intake for it, and destroying a data key or
//!   a tenant's keys shreds every copy, reachable or not.
//!
//! Everything is done in the calling thread, one wish at a time, in the order the core gave
//! them.

mod anchor;
mod carry;
mod clock;
mod config;
mod conflicts;
mod copies;
mod corrections;
mod custody;
mod decisions;
pub mod drill;
mod engine;
mod entries;
mod error;
mod governance;
mod head;
mod home;
mod ids;
mod index;
mod journal;
mod key_ledger;
mod keyring;
mod kinds;
mod labelling;
mod pages;
mod pickup;
mod plan;
mod query;
mod rebuild;
mod report;
mod resolve;
mod s3;
mod spot;
mod status;
mod volume;
mod volume_log;
mod volume_settings;
mod words;

pub use anchor::{
    HeadChoice, HeadResolution, HeadSituation, HeadStanding, check_head, resolve_head,
};
pub use clock::{HostClock, ManualHostClock, SystemHostClock};
pub use config::{EngineConfig, PlaceSpec, VolumeSpec};
pub use corrections::CorrectionRefusal;
pub use custody::{CheckedOut, Custody, CustodyChange};
pub use engine::Engine;
pub use error::EngineError;
pub use governance::certify::{
    CertificateError, CertificateKey, KeyFileError, verify_certificate, verify_certificate_bytes,
};
pub use governance::rebuild::rebuild_governance;
pub use governance::{GovernOutcome, GovernanceError};
pub use head::{HEAD_HEADER, HeadFile, HeadMark, HeadRead};
/// The engine's one error type: every failure is one of its variants, with its data.
pub type SmritiError = EngineError;
pub use conflicts::{Conflict, FactView, ReadingView, conflict_id};
pub use decisions::{Choice, DECISIONS_FOLDER, DecisionRecord, choice_name};
pub use error::ResolveError;
pub use ids::Sha256Chain;
pub use index::{Index, IndexLimits, ScanRequest, ScanRule};
pub use journal::{JOURNAL_ASIDE_FOLDER, JOURNAL_FOLDER, record_key};
pub use key_ledger::{
    KEY_LEDGER_FILE, KeyEvent, KeyId, LedgerLine, append_key_event, read_key_ledger, shred_key,
};
pub use keyring::{
    ARCHIVE_TENANT, CopyDigest, DATA_KEYS_FOLDER, DestroyedKeys, Entry, EscrowRequest, KeyError,
    KeyRing, KeyWrapping, LedgerState, LocalKeks, RecoverRequest, Recovered, Rewrapped,
    SHELF_FOLDER, ShelfItem, Shelved, TENANT_KEYS_FOLDER, TENANT_LABEL, TenantKeys, TenantName,
    WrapError, destroy_data_key, destroy_tenant_keys, escrow_tenant_key, kek_path, new_tenant_key,
    recover_tenant, rewrap_tenant, rewrap_tenant_with,
};
pub use kinds::{ChoiceKind, ConflictKind, kind_of_difference, possible_kinds};
pub use labelling::label_history;
pub use pickup::Offer;
pub use query::{
    BelowRow, GROUPS_MAX_DEFAULT, LabelRow, LossRow, OldestRow, Protection, QueryError, QueryRule,
    protection,
};
pub use rebuild::rebuild_index;
pub use report::{AdoptReport, Report};
pub use resolve::{Decider, Preview, RecordRef, Resolution, conflicts, preview, resolve};
pub use s3::{S3Refusal, S3Spec};
pub use status::ThreeTwoOneTotals;
pub use volume::{VolumeAge, VolumeCheck, VolumeEvent};
pub use volume_log::{CheckIn, CheckOut, Reason, VOLUME_LOG_FOLDER};
pub use volume_settings::{
    CHECKOUT_ALERT_DEFAULT_MS, CheckOnAttach, MEDIA_LIFE_DAYS_MAX, RENEWAL_AGE_DEFAULT_MS,
    RENEWAL_AGE_MAX_MS, RENEWAL_AGE_MIN_MS, SettingProblem, VolumeChange, VolumeLogEntry,
    VolumeRegistration, VolumeSettings,
};
