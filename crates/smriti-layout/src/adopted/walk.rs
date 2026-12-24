//! The walk over an adopted tree: three levels (root, source, group), each folder read whole,
//! sorted and bounded, no recursion. Only one folder per level is in memory at a time.

use std::fs;
use std::ops::ControlFlow;
use std::path::Path;

use super::entry::{GroupFolder, Reader};
use super::{AdoptConfig, AdoptSummary, ForeignDigestChecker, Found, SkipReason};
use crate::error::LayoutError;

/// What an entry of a folder is, without following links.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Folder,
    File,
    Link,
    Special,
}

/// One entry of a folder. A name that is not UTF-8 is kept in lossy form, marked.
#[derive(Clone, Debug)]
struct Named {
    name: String,
    utf8: bool,
    kind: Kind,
}

type Flow = Result<ControlFlow<()>, LayoutError>;

/// Walks the tree; see [`super::adopt`].
pub fn walk(
    root: &Path,
    config: &AdoptConfig,
    checker: Option<&dyn ForeignDigestChecker>,
    visit: &mut dyn FnMut(Found) -> ControlFlow<()>,
) -> Result<AdoptSummary, LayoutError> {
    let mut walker = Walker {
        root,
        config,
        reader: Reader { config, checker },
        visit,
        summary: AdoptSummary::default(),
    };
    let flow = walker.root_level()?;
    walker.summary.stopped = flow.is_break();
    Ok(walker.summary)
}

struct Walker<'a> {
    root: &'a Path,
    config: &'a AdoptConfig,
    reader: Reader<'a>,
    visit: &'a mut dyn FnMut(Found) -> ControlFlow<()>,
    summary: AdoptSummary,
}

impl Walker<'_> {
    fn emit(&mut self, found: Found) -> ControlFlow<()> {
        let summary = &mut self.summary;
        match &found {
            Found::Object(entry) => {
                summary.objects = summary.objects.saturating_add(1);
                summary.bytes = summary.bytes.saturating_add(entry.size);
            }
            Found::OrphanManifest { .. } => summary.orphans = summary.orphans.saturating_add(1),
            Found::Skipped { .. } => summary.skipped = summary.skipped.saturating_add(1),
        }
        (self.visit)(found)
    }

    fn skip(&mut self, path: String, reason: SkipReason) -> ControlFlow<()> {
        self.emit(Found::Skipped { path, reason })
    }

    fn root_level(&mut self) -> Flow {
        for named in read_sorted(self.root, self.config.entries_per_folder_max)? {
            let flow = match (skip_reason(&named), named.kind) {
                (Some(reason), _kind) => self.skip(named.name, reason),
                (None, Kind::File) => self.skip(named.name, SkipReason::NotInAGroup),
                (None, Kind::Folder | Kind::Link | Kind::Special) => {
                    if self.config.skipped_folders.contains(&named.name) {
                        self.skip(named.name, SkipReason::NotData)
                    } else {
                        self.source_level(&named.name)?
                    }
                }
            };
            if flow.is_break() {
                return Ok(flow);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn source_level(&mut self, source: &str) -> Flow {
        let folder = self.root.join(source);
        for named in read_sorted(&folder, self.config.entries_per_folder_max)? {
            let path = format!("{source}/{}", named.name);
            let flow = match (skip_reason(&named), named.kind) {
                (Some(reason), _kind) => self.skip(path, reason),
                (None, Kind::File) => self.skip(path, SkipReason::NotInAGroup),
                (None, Kind::Folder | Kind::Link | Kind::Special) => {
                    self.group_level(source, &named.name)?
                }
            };
            if flow.is_break() {
                return Ok(flow);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    fn group_level(&mut self, source: &str, group: &str) -> Flow {
        let folder = self.root.join(source).join(group);
        let entries = read_sorted(&folder, self.config.entries_per_folder_max)?;
        let place = GroupFolder {
            folder,
            source,
            group,
        };
        for named in &entries {
            let flow = self.group_entry(&place, &entries, named);
            if flow.is_break() {
                return Ok(flow);
            }
        }
        Ok(ControlFlow::Continue(()))
    }

    /// One entry of a group: a data file (with or without its manifest), a manifest (taken with
    /// its file, or an orphan), or something skipped.
    fn group_entry(
        &mut self,
        place: &GroupFolder<'_>,
        entries: &[Named],
        named: &Named,
    ) -> ControlFlow<()> {
        let path = format!("{}/{}/{}", place.source, place.group, named.name);
        if let Some(reason) = skip_reason(named) {
            return self.skip(path, reason);
        }
        if named.kind != Kind::File {
            return self.skip(path, SkipReason::FolderInGroup);
        }
        let suffix = self.config.manifest_suffix.as_str();
        if let Some(base) = named
            .name
            .strip_suffix(suffix)
            .filter(|base| !base.is_empty())
        {
            if is_file(entries, base) {
                return ControlFlow::Continue(());
            }
            return self.emit(Found::OrphanManifest { path });
        }
        let has_manifest = is_file(entries, &format!("{}{suffix}", named.name));
        match self.reader.read_entry(place, &named.name, has_manifest) {
            Ok(entry) => self.emit(Found::Object(entry)),
            Err(_error) => self.skip(path, SkipReason::Unreadable),
        }
    }
}

/// Why an entry is skipped whatever its level: a bad name, a link, a special file.
fn skip_reason(named: &Named) -> Option<SkipReason> {
    if !named.utf8 {
        return Some(SkipReason::NameNotUtf8);
    }
    match named.kind {
        Kind::Link => Some(SkipReason::Link),
        Kind::Special => Some(SkipReason::Special),
        Kind::Folder | Kind::File => None,
    }
}

/// Whether the sorted `entries` hold a regular file called `name`.
fn is_file(entries: &[Named], name: &str) -> bool {
    entries
        .binary_search_by(|named| named.name.as_str().cmp(name))
        .ok()
        .and_then(|index| entries.get(index))
        .is_some_and(|named| named.kind == Kind::File && named.utf8)
}

/// The entries of the folder at `path`, sorted by name bytes. Refuses a folder with more than
/// `entries_max` entries, so memory stays bounded.
fn read_sorted(path: &Path, entries_max: u32) -> Result<Vec<Named>, LayoutError> {
    let mut entries: Vec<Named> = Vec::new();
    let mut seen: u32 = 0;
    for entry in fs::read_dir(path).map_err(LayoutError::io("read folder"))? {
        let entry = entry.map_err(LayoutError::io("read folder entry"))?;
        seen = seen.saturating_add(1);
        if seen > entries_max {
            return Err(LayoutError::FolderTooLarge { entries_max });
        }
        let file_type = entry
            .file_type()
            .map_err(LayoutError::io("read entry type"))?;
        let kind = if file_type.is_symlink() {
            Kind::Link
        } else if file_type.is_dir() {
            Kind::Folder
        } else if file_type.is_file() {
            Kind::File
        } else {
            Kind::Special
        };
        let os_name = entry.file_name();
        let utf8 = os_name.to_str().is_some();
        entries.push(Named {
            name: os_name.to_string_lossy().into_owned(),
            utf8,
            kind,
        });
    }
    entries.sort_unstable_by(|left, right| left.name.cmp(&right.name));
    Ok(entries)
}
