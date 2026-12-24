//! Rebuilding the list of objects from a native store's files alone: one line per object folder,
//! in the place's listing order, streamed, holding one folder's facts at a time. The same files
//! give the same bytes.

use std::io::{Read, Write};
use std::ops::ControlFlow;

use smriti_store::{Listed, Place, Prefix};

use super::manifest::{ObjectManifest, percent_encode};
use super::{CONTENT_FILE, ObjectState, SIDECAR_FILE, read_object};
use crate::error::LayoutError;
use crate::object_id::ObjectId;

/// The first line of every native listing; the number is the format's version.
pub const NATIVE_LISTING_HEADER: &str = "smriti-native-listing 1";
/// Components of an object folder's key prefix: three tuples and the full hash.
const FOLDER_COMPONENTS: usize = 4;
/// The id line lies within this many bytes of a manifest's start.
const ID_BYTES_WITHIN: u64 = 256;

/// Counts of a rebuilt listing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeSummary {
    /// Complete objects.
    pub objects: u64,
    /// Object folders without a sidecar.
    pub unfinished: u64,
    /// Object folders with a sidecar whose manifest cannot be read or does not match.
    pub unreadable: u64,
    /// Bytes of the complete objects.
    pub bytes: u64,
}

/// The folder being gathered: its prefix and whether its content and sidecar were seen.
#[derive(Default)]
struct Folder {
    prefix: String,
    content: bool,
    sidecar: bool,
}

/// Writes the listing of every object at `place` to `out`.
pub fn write_native_listing(
    place: &dyn Place,
    out: &mut dyn Write,
) -> Result<NativeSummary, LayoutError> {
    writeln!(out, "{NATIVE_LISTING_HEADER}").map_err(LayoutError::io("write listing"))?;
    let mut gatherer = Gatherer {
        place,
        out,
        summary: NativeSummary::default(),
        folder: Folder::default(),
    };
    let mut failure: Option<LayoutError> = None;
    let mut visit = |listed: Listed| match gatherer.gather(&listed) {
        Ok(()) => ControlFlow::Continue(()),
        Err(error) => {
            failure = Some(error);
            ControlFlow::Break(())
        }
    };
    let _end = place.list(&Prefix::root(), &mut visit)?;
    if let Some(error) = failure {
        return Err(error);
    }
    gatherer.finish_folder()?;
    let summary = gatherer.summary;
    let totals = format!(
        "end objects={} unfinished={} unreadable={} bytes={}",
        summary.objects, summary.unfinished, summary.unreadable, summary.bytes
    );
    writeln!(gatherer.out, "{totals}").map_err(LayoutError::io("write listing"))?;
    Ok(summary)
}

/// Gathers the files of one object folder at a time and writes its line when the folder ends.
struct Gatherer<'a> {
    place: &'a dyn Place,
    out: &'a mut dyn Write,
    summary: NativeSummary,
    folder: Folder,
}

impl Gatherer<'_> {
    /// Takes one listed file, finishing the previous folder first.
    fn gather(&mut self, listed: &Listed) -> Result<(), LayoutError> {
        let components: Vec<&str> = listed.key.components().collect();
        let Some((name, parents)) = components.split_last() else {
            return Ok(());
        };
        if parents.len() != FOLDER_COMPONENTS {
            return Ok(());
        }
        let prefix = parents.join("/");
        if prefix != self.folder.prefix {
            self.finish_folder()?;
            self.folder = Folder {
                prefix,
                content: false,
                sidecar: false,
            };
        }
        if *name == CONTENT_FILE {
            self.folder.content = true;
        } else if *name == SIDECAR_FILE {
            self.folder.sidecar = true;
        }
        Ok(())
    }

    /// Writes the line of the folder gathered so far.
    fn finish_folder(&mut self) -> Result<(), LayoutError> {
        let folder = &self.folder;
        let summary = &mut self.summary;
        let place = self.place;
        let out = &mut *self.out;
        if folder.prefix.is_empty() {
            return Ok(());
        }
        if !folder.sidecar {
            summary.unfinished = summary.unfinished.saturating_add(1);
            let state = if folder.content { "content" } else { "empty" };
            return writeln!(out, "unfinished {} {state}", folder.prefix)
                .map_err(LayoutError::io("write listing"));
        }
        let state = match id_of_folder(place, &folder.prefix)? {
            Some(id) => read_object(place, &id).ok(),
            None => None,
        };
        let Some(ObjectState::Committed(manifest)) = state else {
            summary.unreadable = summary.unreadable.saturating_add(1);
            return writeln!(out, "unreadable {}", folder.prefix)
                .map_err(LayoutError::io("write listing"));
        };
        summary.objects = summary.objects.saturating_add(1);
        summary.bytes = summary.bytes.saturating_add(manifest.size);
        let line = object_line(&manifest);
        writeln!(out, "{line}").map_err(LayoutError::io("write listing"))
    }
}

/// The id named by a folder's manifest. The folder's last component is the hash of the
/// identifier, not the id, so the id is read from the manifest and the folder checked against it.
fn id_of_folder(place: &dyn Place, prefix: &str) -> Result<Option<ObjectId>, LayoutError> {
    let key = smriti_store::Key::new(&format!("{prefix}/{}", super::MANIFEST_FILE))
        .map_err(|problem| LayoutError::Place(smriti_store::PlaceError::InvalidKey(problem)))?;
    let reader = place.get(&key)?;
    let mut head = Vec::new();
    let _count = reader
        .take(ID_BYTES_WITHIN)
        .read_to_end(&mut head)
        .map_err(LayoutError::io("read manifest"))?;
    let first_lines = String::from_utf8_lossy(&head);
    let id = first_lines
        .lines()
        .nth(1)
        .and_then(|line| line.strip_prefix("id "))
        .and_then(ObjectId::from_hex);
    Ok(id.filter(|found| super::object_folder(found) == prefix))
}

/// The listing line of one complete object.
fn object_line(manifest: &ObjectManifest) -> String {
    let derived = manifest
        .derived_from
        .map_or_else(|| "-".to_owned(), |origin| origin.to_hex());
    let names: Vec<String> = manifest
        .names
        .iter()
        .map(|name| percent_encode(name))
        .collect();
    format!(
        "object {} {} derived-from={derived} names={}",
        manifest.id,
        manifest.size,
        names.join(",")
    )
}
