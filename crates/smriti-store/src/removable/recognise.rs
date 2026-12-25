//! Recognising a mounted volume without writing to it: is it one of ours, and do its files agree
//! with its manifest?

use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::path::Path;

use super::error::VolumeError;
use super::folder_name::VolumeFolder;
use super::label::{ArchiveId, VolumeLabel};
use super::manifest::Manifest;
use super::{hash_file, read_label_in, read_manifest_in, walk_files};
use crate::error::PlaceError;
use crate::folder::{FolderPlace, FolderSetup};
use crate::key::Key;
use crate::place::{Listed, Place};

/// The instance number of the read-only folder place recognition opens; it grants no holds.
const RECOGNITION_INSTANCE: u64 = 0;

/// How closely files are compared with the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// By name and size only: quick, and blind to a change that keeps the size.
    Sizes,
    /// By name, size and SHA-256: every byte of the volume is read once.
    Hashes,
}

/// What a mounted volume turned out to be. Closed: every case is one of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recognition {
    /// One of ours, and every file agrees with the manifest.
    Ours {
        /// Its label.
        label: VolumeLabel,
    },
    /// No label: not a volume of any archive. Nothing may be written to it without a person's
    /// decision.
    Unknown,
    /// A volume of another archive. Nothing is written to it.
    OtherArchive {
        /// Its label.
        label: VolumeLabel,
    },
    /// One of ours, but its files differ from its manifest.
    OursWithDifferences {
        /// Its label.
        label: VolumeLabel,
        /// Listed in the manifest, absent from the volume.
        missing: Vec<Key>,
        /// On the volume, not listed in the manifest.
        extra: Vec<Key>,
        /// On the volume with another size (or, comparing hashes, other bytes) than listed.
        changed: Vec<Key>,
    },
}

impl Recognition {
    /// The label read, when the volume has one.
    pub fn label(&self) -> Option<VolumeLabel> {
        match self {
            Recognition::Unknown => None,
            Recognition::Ours { label }
            | Recognition::OtherArchive { label }
            | Recognition::OursWithDifferences { label, .. } => Some(*label),
        }
    }

    /// True for a volume of ours, with or without differences.
    pub fn is_ours(&self) -> bool {
        matches!(
            self,
            Recognition::Ours { .. } | Recognition::OursWithDifferences { .. }
        )
    }
}

/// The differences found by a walk, sorted by key.
#[derive(Default)]
struct Differences {
    missing: Vec<Key>,
    extra: Vec<Key>,
    changed: Vec<Key>,
}

/// Recognises the volume mounted at `root` for the archive `archive`, comparing its files with
/// its manifest at `depth`. Writes nothing.
pub fn recognise(
    root: &Path,
    archive: ArchiveId,
    depth: Depth,
) -> Result<Recognition, VolumeError> {
    recognise_in(root, &VolumeFolder::default(), archive, depth)
}

/// How a host recognises a mounted volume. The default, [`DefaultRecogniser`], reads the label
/// and compares the files with the manifest; a host may wrap it to add checks of its own (a
/// label it refuses, a serial number it expects), but must not write to the volume.
pub trait Recogniser: Send + Sync {
    /// Recognises the volume at `root`, its label and manifest in `name`, for an archive, comparing
    /// at a depth.
    fn recognise(
        &self,
        root: &Path,
        name: &VolumeFolder,
        for_archive: (ArchiveId, Depth),
    ) -> Result<Recognition, VolumeError>;
}

/// The recogniser shipped: [`recognise_in`].
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultRecogniser;

impl Recogniser for DefaultRecogniser {
    fn recognise(
        &self,
        root: &Path,
        name: &VolumeFolder,
        (archive, depth): (ArchiveId, Depth),
    ) -> Result<Recognition, VolumeError> {
        recognise_in(root, name, archive, depth)
    }
}

/// As [`recognise`], with the label and manifest in `name` at the root.
pub fn recognise_in(
    root: &Path,
    name: &VolumeFolder,
    archive: ArchiveId,
    depth: Depth,
) -> Result<Recognition, VolumeError> {
    let Some(label) = read_label_in(root, name)? else {
        return Ok(Recognition::Unknown);
    };
    if label.archive != archive {
        return Ok(Recognition::OtherArchive { label });
    }
    let folder = FolderPlace::open(root, FolderSetup::new(RECOGNITION_INSTANCE))?;
    if folder.id() != label.volume {
        let place = folder.id();
        let label = label.volume;
        return Err(VolumeError::LabelDisagrees { label, place });
    }
    let manifest = read_manifest_in(root, name)?;
    let found = compare(&folder, &manifest, depth)?;
    if found.missing.is_empty() && found.extra.is_empty() && found.changed.is_empty() {
        return Ok(Recognition::Ours { label });
    }
    Ok(Recognition::OursWithDifferences {
        label,
        missing: found.missing,
        extra: found.extra,
        changed: found.changed,
    })
}

/// Walks the volume once and compares each file with the manifest.
fn compare(
    folder: &FolderPlace,
    manifest: &Manifest,
    depth: Depth,
) -> Result<Differences, VolumeError> {
    let mut unseen: BTreeSet<&Key> = manifest.iter().map(|(key, _)| key).collect();
    let mut found = Differences::default();
    let mut failed: Option<PlaceError> = None;
    let _end = walk_files(folder, &mut |listed: Listed| {
        let _seen = unseen.remove(&listed.key);
        match differs(folder, manifest, &listed, depth) {
            Ok(None) => {}
            Ok(Some(true)) => found.changed.push(listed.key),
            Ok(Some(false)) => found.extra.push(listed.key),
            Err(error) => {
                failed = Some(error);
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })?;
    if let Some(error) = failed {
        return Err(VolumeError::Place(error));
    }
    found.missing = unseen.into_iter().cloned().collect();
    found.extra.sort_unstable();
    found.changed.sort_unstable();
    Ok(found)
}

/// How one file differs: none when it agrees, `Some(true)` when changed, `Some(false)` when
/// the manifest does not list it.
fn differs(
    folder: &FolderPlace,
    manifest: &Manifest,
    listed: &Listed,
    depth: Depth,
) -> Result<Option<bool>, PlaceError> {
    let Some(entry) = manifest.get(&listed.key) else {
        return Ok(Some(false));
    };
    if entry.size != listed.size {
        return Ok(Some(true));
    }
    match depth {
        Depth::Sizes => Ok(None),
        Depth::Hashes => {
            let read = hash_file(folder, &listed.key)?;
            Ok((read != *entry).then_some(true))
        }
    }
}
