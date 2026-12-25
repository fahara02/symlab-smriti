//! The removable-volume place: a disk that is carried away and brought back. Underneath it is a
//! folder place, with the same create-only recipe (temporary file, fsync, no-replace rename,
//! folder fsync, read-back). Beside the place's id, in the bookkeeping folder, it keeps:
//!
//! - a label (`volume-label`): the volume's id, the archive it belongs to, when it was first
//!   written and its media's declared life, written once;
//! - a manifest (`volume-manifest`): every file on the volume with its size and SHA-256, as a
//!   log appended and flushed after each write and removal.
//!
//! [`recognise`] reads a volume without writing to it and says whose it is and how it differs
//! from its manifest. A volume is offline-only by nature: nothing is removed from it
//! automatically, which the engine declares.

mod book;
mod error;
mod folder_name;
mod label;
mod manifest;
mod recognise;

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

pub use error::VolumeError;
pub use folder_name::{FolderNameProblem, VolumeFolder};
pub use label::{ArchiveId, LABEL_HEADER, LabelProblem, VolumeLabel};
pub use manifest::{MANIFEST_HEADER, Manifest, ManifestEntry, ManifestProblem, ReadLog};
pub use recognise::{DefaultRecogniser, Depth, Recogniser, Recognition, recognise, recognise_in};

use self::book::Book;
use crate::digest::sha256_of;
use crate::error::PlaceError;
use crate::folder::{FolderPlace, FolderSetup, sync_folder};
use crate::ids::{Mono, PlaceId};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Cloned, Head, HoldStatus, HoldTicket, ListEnd, Listed, Place, Receipt, Removed,
};

/// The label's file, in the bookkeeping folder.
pub const LABEL_FILE: &str = "volume-label";
/// The manifest's log, in the bookkeeping folder.
pub const MANIFEST_FILE: &str = "volume-manifest";
/// Most files one volume's manifest lists: it bounds the memory the manifest takes.
pub const MANIFEST_ENTRIES_MAX: u64 = 1_000_000;
/// Bytes read at a time when a file is hashed for the manifest.
const HASH_BUFFER_BYTES: u32 = 65_536;

/// A removable volume used as a place.
pub struct RemovablePlace {
    folder: FolderPlace,
    label: VolumeLabel,
    book: Mutex<Book>,
}

impl RemovablePlace {
    /// Makes the existing folder `root` (the mounted volume) a volume with `label`: the place
    /// id is the label's volume id; the label and an empty manifest are written create-only and
    /// flushed. Refuses a folder that is already a place.
    pub fn create(
        root: &Path,
        label: VolumeLabel,
        setup: FolderSetup,
    ) -> Result<RemovablePlace, VolumeError> {
        RemovablePlace::create_in(root, &VolumeFolder::default(), label, setup)
    }

    /// As [`RemovablePlace::create`], with the label and manifest in `name` at the root.
    pub fn create_in(
        root: &Path,
        name: &VolumeFolder,
        label: VolumeLabel,
        setup: FolderSetup,
    ) -> Result<RemovablePlace, VolumeError> {
        let folder_path = bookkeeping(root, name);
        if folder_path.join(LABEL_FILE).exists() {
            return Err(VolumeError::LabelExists);
        }
        let folder = FolderPlace::create(root, label.volume, setup)?;
        if !name.is_default() {
            std::fs::create_dir(&folder_path).map_err(VolumeError::io("create volume folder"))?;
            let _synced = sync_folder(root).map_err(VolumeError::io("sync volume root"))?;
        }
        write_new(&folder_path.join(LABEL_FILE), &label.encode())?;
        let empty = Manifest::default().encode();
        write_new(&folder_path.join(MANIFEST_FILE), &empty)?;
        let _synced =
            sync_folder(&folder_path).map_err(VolumeError::io("sync bookkeeping folder"))?;
        let book = Book::open(&folder_path.join(MANIFEST_FILE), MANIFEST_ENTRIES_MAX)?;
        Ok(RemovablePlace {
            folder,
            label,
            book: Mutex::new(book),
        })
    }

    /// Opens the volume at `root`, knowing it by its label. A folder without a label is
    /// refused with [`VolumeError::NoLabel`] and nothing is written to it.
    pub fn open(root: &Path, setup: FolderSetup) -> Result<RemovablePlace, VolumeError> {
        RemovablePlace::open_in(root, &VolumeFolder::default(), setup)
    }

    /// As [`RemovablePlace::open`], with the label and manifest in `name` at the root.
    pub fn open_in(
        root: &Path,
        name: &VolumeFolder,
        setup: FolderSetup,
    ) -> Result<RemovablePlace, VolumeError> {
        let label = read_label_in(root, name)?.ok_or(VolumeError::NoLabel)?;
        let folder = FolderPlace::open(root, setup)?;
        if folder.id() != label.volume {
            let place = folder.id();
            let label = label.volume;
            return Err(VolumeError::LabelDisagrees { label, place });
        }
        let manifest = bookkeeping(root, name).join(MANIFEST_FILE);
        let book = Book::open(&manifest, MANIFEST_ENTRIES_MAX)?;
        Ok(RemovablePlace {
            folder,
            label,
            book: Mutex::new(book),
        })
    }

    /// The volume's label.
    pub fn label(&self) -> VolumeLabel {
        self.label
    }

    /// The folder place under the volume. Writes through it bypass the manifest: use it to
    /// read.
    pub fn folder(&self) -> &FolderPlace {
        &self.folder
    }

    /// The volume's path.
    pub fn root(&self) -> &Path {
        self.folder.root()
    }

    /// The manifest as it stands.
    pub fn manifest(&self) -> Result<Manifest, VolumeError> {
        Ok(self.lock_book()?.manifest().clone())
    }

    /// Removes temporary files left by writes that never finished; see
    /// [`FolderPlace::sweep_temporary_files`].
    pub fn sweep_temporary_files(&self) -> Result<u64, PlaceError> {
        self.folder.sweep_temporary_files()
    }

    fn lock_book(&self) -> Result<MutexGuard<'_, Book>, VolumeError> {
        self.book
            .lock()
            .map_err(|_poisoned| VolumeError::Internal("manifest lock poisoned"))
    }

    /// Lists a file that already lay at `key` with the offered bytes, when the manifest lacks
    /// it (a write whose manifest line was lost to a crash).
    fn note_existing(&self, key: &Key) -> Result<(), PlaceError> {
        let mut book = self.lock_book().map_err(as_place_error)?;
        if book.manifest().get(key).is_some() {
            return Ok(());
        }
        let entry = hash_file(&self.folder, key)?;
        book.added(key, entry).map_err(as_place_error)
    }
}

/// The label of the volume at `root`, read without writing; none when it has no label file.
pub fn read_label(root: &Path) -> Result<Option<VolumeLabel>, VolumeError> {
    read_label_in(root, &VolumeFolder::default())
}

/// As [`read_label`], with the label in `name` at the root.
pub fn read_label_in(root: &Path, name: &VolumeFolder) -> Result<Option<VolumeLabel>, VolumeError> {
    let path = bookkeeping(root, name).join(LABEL_FILE);
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(VolumeError::io("open label")(error)),
    };
    let mut bytes = Vec::new();
    let _count = file
        .take(label::LABEL_BYTES_MAX.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(VolumeError::io("read label"))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > label::LABEL_BYTES_MAX {
        return Err(VolumeError::LabelUnreadable(LabelProblem::TooLong));
    }
    VolumeLabel::decode(&bytes)
        .map(Some)
        .map_err(VolumeError::LabelUnreadable)
}

/// The manifest of the volume at `root`, read without writing.
pub fn read_manifest(root: &Path) -> Result<Manifest, VolumeError> {
    read_manifest_in(root, &VolumeFolder::default())
}

/// As [`read_manifest`], with the manifest in `name` at the root.
pub fn read_manifest_in(root: &Path, name: &VolumeFolder) -> Result<Manifest, VolumeError> {
    book::read_log(
        &bookkeeping(root, name).join(MANIFEST_FILE),
        MANIFEST_ENTRIES_MAX,
    )
    .map(|read| read.manifest)
}

/// The folder of the label and manifest of the volume at `root`.
fn bookkeeping(root: &Path, name: &VolumeFolder) -> PathBuf {
    root.join(name.as_str())
}

/// Writes `bytes` to a new file at `path` and flushes it; never replaces a file.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), VolumeError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(VolumeError::io("create volume file"))?;
    file.write_all(bytes)
        .map_err(VolumeError::io("write volume file"))?;
    file.sync_all().map_err(VolumeError::io("sync volume file"))
}

/// A volume failure seen through the place interface.
fn as_place_error(error: VolumeError) -> PlaceError {
    match error {
        VolumeError::Place(error) => error,
        VolumeError::Io { operation, error } => PlaceError::Io { operation, error },
        VolumeError::Internal(rule) => PlaceError::Internal(rule),
        VolumeError::NoLabel
        | VolumeError::LabelExists
        | VolumeError::LabelUnreadable(_)
        | VolumeError::LabelDisagrees { .. }
        | VolumeError::ManifestUnreadable(_) => PlaceError::NotAPlace,
    }
}

impl Place for RemovablePlace {
    fn id(&self) -> PlaceId {
        self.folder.id()
    }

    fn now(&self) -> Mono {
        self.folder.now()
    }

    /// The folder place's whole recipe, then the file's line in the manifest, flushed. A file
    /// already there with the same bytes is listed if the manifest lacked it.
    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError> {
        match self.folder.put_new(key, source) {
            Ok(receipt) => {
                let entry = ManifestEntry {
                    size: receipt.size,
                    sha256: receipt.sha256,
                };
                let mut book = self.lock_book().map_err(as_place_error)?;
                book.added(key, entry).map_err(as_place_error)?;
                Ok(receipt)
            }
            Err(PlaceError::Exists {
                key: existing,
                same_bytes: true,
            }) => {
                self.note_existing(&existing)?;
                Err(PlaceError::Exists {
                    key: existing,
                    same_bytes: true,
                })
            }
            Err(error) => Err(error),
        }
    }

    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError> {
        self.folder.get(key)
    }

    fn head(&self, key: &Key) -> Result<Head, PlaceError> {
        self.folder.head(key)
    }

    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError> {
        self.folder.list(prefix, visit)
    }

    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError> {
        self.folder.hold(key, duration)
    }

    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError> {
        self.folder.hold_status(ticket)
    }

    /// The folder place's removal, then the file's removal line in the manifest, flushed.
    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError> {
        let removed = self.folder.remove(key, before)?;
        let mut book = self.lock_book().map_err(as_place_error)?;
        book.removed(key).map_err(as_place_error)?;
        Ok(removed)
    }

    fn clone_to(&self, key: &Key, destination: &Path) -> Result<Cloned, PlaceError> {
        self.folder.clone_to(key, destination)
    }

    fn probe(&self) -> Result<Capabilities, PlaceError> {
        self.folder.probe()
    }
}

/// Lists every file under the volume's root with its size, in order; used by recognition.
pub(crate) fn walk_files(
    folder: &FolderPlace,
    visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
) -> Result<ListEnd, PlaceError> {
    folder.list(&Prefix::root(), visit)
}

/// The size and SHA-256 of the file at `key`, read whole.
pub(crate) fn hash_file(folder: &FolderPlace, key: &Key) -> Result<ManifestEntry, PlaceError> {
    let mut reader = folder.get(key)?;
    let (size, sha256) =
        sha256_of(&mut reader, HASH_BUFFER_BYTES).map_err(PlaceError::io("hash file"))?;
    Ok(ManifestEntry { size, sha256 })
}
