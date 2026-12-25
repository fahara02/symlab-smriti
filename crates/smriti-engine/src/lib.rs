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
//! - the index is a cache: every record, folded from the facts the core commits, kept encoded
//!   in memory and written to a file; [`rebuild_index`] makes it again from the places' journals.
//!
//! - removable volumes are attached when the host says they are mounted: recognised and checked
//!   without writing before anything waits on them runs ([`Engine::attach_volume`]).
//!
//! Everything is done in the calling thread, one wish at a time, in the order the core gave
//! them.

mod carry;
mod clock;
mod config;
mod copies;
mod custody;
mod engine;
mod error;
mod home;
mod ids;
mod index;
mod journal;
mod pickup;
mod rebuild;
mod report;
mod volume;
mod volume_log;
mod volume_settings;

pub use clock::{HostClock, ManualHostClock, SystemHostClock};
pub use config::{EngineConfig, PlaceSpec, VolumeSpec};
pub use custody::{CheckedOut, Custody, CustodyChange};
pub use engine::Engine;
pub use error::EngineError;
pub use ids::Sha256Chain;
pub use index::Index;
pub use journal::{JOURNAL_FOLDER, record_key};
pub use pickup::Offer;
pub use rebuild::rebuild_index;
pub use report::{AdoptReport, Report};
pub use volume::{VolumeAge, VolumeCheck, VolumeEvent};
pub use volume_log::{CheckIn, CheckOut, Reason, VOLUME_LOG_FOLDER};
pub use volume_settings::{
    CHECKOUT_ALERT_DEFAULT_MS, CheckOnAttach, MEDIA_LIFE_DAYS_MAX, RENEWAL_AGE_DEFAULT_MS,
    RENEWAL_AGE_MAX_MS, RENEWAL_AGE_MIN_MS, SettingProblem, VolumeChange, VolumeLogEntry,
    VolumeRegistration, VolumeSettings,
};
