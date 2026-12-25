//! The pick-up place: objects offered and not yet accepted, each with the file its bytes come
//! from and the manifest its copies will carry. An offer leaves when the object is accepted,
//! was accepted before, or could not be accepted; at most the core's incoming slots wait.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use smriti_core::{ByteCount, EventKind, ForeignDigest, Incoming, ObjectId};
use smriti_layout::adopted::AdoptedEntry;
use smriti_layout::native::manifest::ObjectManifest;

use crate::ids::{core_object, layout_object};

/// An object offered: its file, and the manifest its copies will carry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The file the bytes are read from, never written.
    pub path: PathBuf,
    /// What is known of the object: id, size, origin, names, the sender's own hashes.
    pub manifest: ObjectManifest,
}

impl Offer {
    /// The offer of a file of an adopted tree at `root`: its origin is its source folder, its
    /// name its path below the root.
    pub fn from_adopted(root: &Path, entry: &AdoptedEntry) -> Offer {
        let name = format!("{}/{}/{}", entry.source, entry.group, entry.file);
        let path = root
            .join(&entry.source)
            .join(&entry.group)
            .join(&entry.file);
        let manifest = ObjectManifest {
            id: entry.id,
            size: entry.size,
            origin: entry.source.clone(),
            derived_from: None,
            foreign: entry.foreign.iter().cloned().collect(),
            names: vec![name],
        };
        Offer { path, manifest }
    }

    /// The object's id.
    pub fn object(&self) -> ObjectId {
        core_object(self.manifest.id)
    }

    /// What the core is told.
    pub fn incoming(&self) -> Incoming {
        let foreign = self
            .manifest
            .foreign
            .iter()
            .map(|digest| ForeignDigest {
                method: digest.method.clone(),
                value: digest.value.as_bytes().to_vec(),
            })
            .collect();
        Incoming {
            object: self.object(),
            size: ByteCount(self.manifest.size),
            derived_from: self.manifest.derived_from.map(core_object),
            foreign,
        }
    }
}

/// The offers waiting.
#[derive(Debug, Default)]
pub struct Pickup {
    waiting: BTreeMap<ObjectId, Offer>,
}

impl Pickup {
    /// Keeps an offer until its object leaves the pick-up place.
    pub fn insert(&mut self, offer: Offer) {
        let _earlier = self.waiting.insert(offer.object(), offer);
    }

    /// Drops an offer.
    pub fn remove(&mut self, object: ObjectId) {
        let _gone = self.waiting.remove(&object);
    }

    /// The manifest of a waiting object.
    pub fn manifest(&self, object: ObjectId) -> Option<&ObjectManifest> {
        self.waiting.get(&object).map(|offer| &offer.manifest)
    }

    /// Opens a waiting object's file.
    pub fn open(&self, object: ObjectId) -> Option<Box<dyn Read>> {
        let offer = self.waiting.get(&object)?;
        let file = File::open(&offer.path).ok()?;
        Some(Box::new(file))
    }

    /// Lets an object go once the archive has decided about it.
    pub fn note(&mut self, kind: &EventKind) {
        match kind {
            EventKind::Receipt {
                object,
                first: true,
                ..
            }
            | EventKind::AlreadyAccepted { object }
            | EventKind::NotAccepted { object } => self.remove(*object),
            EventKind::Receipt { first: false, .. }
            | EventKind::Opened { .. }
            | EventKind::Replayed { .. }
            | EventKind::Stopped(_)
            | EventKind::Resumed { .. }
            | EventKind::Committed { .. }
            | EventKind::RemovalLate { .. }
            | EventKind::Compared { .. } => {}
        }
    }
}

/// A manifest made from the index's record, for a copy whose source has no readable manifest:
/// the facts the journal keeps, with no origin or names.
pub fn manifest_from_record(record: &smriti_core::ObjectRecord) -> ObjectManifest {
    let foreign = record
        .foreign
        .iter()
        .map(|digest| smriti_layout::ForeignDigest {
            method: digest.method.clone(),
            value: String::from_utf8_lossy(&digest.value).into_owned(),
        })
        .collect();
    ObjectManifest {
        id: layout_object(record.object),
        size: record.size.0,
        origin: String::new(),
        derived_from: record.derived_from.map(layout_object),
        foreign,
        names: Vec::new(),
    }
}
