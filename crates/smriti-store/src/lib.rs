//! Places where copies live. One small interface, [`Place`], with no overwrite in it; a folder
//! place, [`FolderPlace`]; a removable-volume place, [`RemovablePlace`], that knows itself by
//! its label and lists its files in a manifest; and a contract suite, [`contract`], that every
//! place must pass.
//!
//! The types here are plain on purpose (`PlaceId`, `Mono`, `Key`), so they can be joined to the
//! core's own types later without this crate depending on the core.
//!
//! ```no_run
//! use smriti_store::{FolderPlace, FolderSetup, Key, Place, PlaceId};
//! # fn main() -> Result<(), smriti_store::PlaceError> {
//! let place = FolderPlace::create("/srv/place".as_ref(), PlaceId([7; 16]), FolderSetup::new(1))?;
//! let key = Key::new("3c0/ff4/240/content")?;
//! let receipt = place.put_new(&key, &mut &b"bytes"[..])?;
//! assert_eq!(receipt.size, 5);
//! # Ok(())
//! # }
//! ```

pub mod contract;
pub mod contract_sealing;
mod digest;
mod error;
mod external;
mod fault;
mod folder;
mod hold;
mod ids;
mod key;
mod place;
pub mod remote;
mod removable;
mod s3;
mod seal;

pub use digest::{copy_hashing, sha256_bytes, sha256_of};
pub use error::{CloneRefusal, PlaceError, Refusal, RemoteFault, SealFault, StoreCode, SyncTarget};
pub use external::{
    CheckMode, CheckSchedule, CheckedBy, DigestHeader, ExternalCheck, ExternalConfig,
    ExternalLimits, ExternalPlace,
};
pub use fault::{FaultAt, FaultHook, NoFaults, PutStep};
pub use folder::{BOOKKEEPING_FOLDER, FolderLimits, FolderPlace, FolderSetup};
pub use ids::{Mono, MonotonicClock, PlaceId, Sha256Bytes, SystemClock, to_hex};
pub use key::{COMPONENT_BYTES_MAX, COMPONENTS_MAX, KEY_BYTES_MAX, Key, KeyProblem, Prefix};
pub use place::{
    Capabilities, Capability, Cloned, CreatedBy, DirectorySync, FsyncCost, Head, HoldStatus,
    HoldTicket, ListEnd, Listed, Place, ReadBack, Receipt, Removed,
};
pub use remote::sigv4::Credentials;
pub use remote::wall::{FixedWallClock, SystemWallClock, WallClock};
pub use removable::{
    ArchiveId, Depth, LABEL_FILE, LABEL_HEADER, LabelProblem, MANIFEST_ENTRIES_MAX, MANIFEST_FILE,
    MANIFEST_HEADER, Manifest, ManifestEntry, ManifestProblem, ReadLog, Recognition,
    RemovablePlace, VolumeError, VolumeLabel, read_label, read_manifest, recognise,
};
pub use removable::{
    DefaultRecogniser, FolderNameProblem, Recogniser, VolumeFolder, read_label_in,
    read_manifest_in, recognise_in,
};
pub use s3::{
    RetentionMode, S3Config, S3Limits, S3Place, S3Setup, StoreCapabilities, StoreLock,
    create_bucket,
};
pub use seal::{
    CHUNK_BYTES, DATA_KEY_ID_BYTES, DataKey, DataKeyId, ESCROW_FILE_HEADER, EscrowCost, FileKey,
    FileKeys, KEY_FILE_HEADER, MAGIC_V1, MAGIC_V2, MemoryKeys, OpeningReader, Owner,
    PASSPHRASE_BYTES_MIN, Passphrase, PlaceLocation, SealKey, SealedPlace, SealingReader,
    WRAPPED_KEY_BYTES, check_escrow, escrow_key_id, open_description, open_escrow, plain_size,
    restore_key_file, seal_description, unwrap_data_key, wrap_data_key, write_escrow,
    write_escrow_with, write_key_file, write_new_key_file,
};
