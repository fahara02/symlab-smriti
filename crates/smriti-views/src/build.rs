//! Building a people's view: a folder tree of reflink clones of the current objects at one
//! place, named by a rule. Retired and withdrawn objects are hidden. Copies at the place that
//! the journal does not account for (their accept or correction record is missing) are counted
//! and reported, never shown. A reflink the file system refuses stops the build with its
//! reason, unless a person allowed copying. The tree is built new and switched in whole.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io;
use std::ops::ControlFlow;
use std::path::Path;

use smriti_core::{CopyState, ObjectId, ObjectRecord, PlaceId};
use smriti_engine::{HeadFile, Index, JOURNAL_FOLDER};
use smriti_layout::native::{self, ObjectState, SIDECAR_FILE};
use smriti_store::{CloneRefusal, FolderPlace, Listed, Place, PlaceError, Prefix};

use crate::error::{JournalSign, ViewError};
use crate::lock::ShareLock;
use crate::naming::{LabelSource, Names, Naming, NamingRule, wanted_path};
use crate::switch::{current_generation, fresh_tree, remove_tree, switch_to, tree_path};

/// Examples of unaccounted copies kept in a report.
const EXAMPLES_MAX: usize = 16;

/// Whether a person allowed plain copies where a reflink is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyPermission {
    /// Reflinks only: a refusal stops the build (the default).
    ReflinkOnly,
    /// A person allowed full copies where the file system refuses a reflink.
    CopyAllowed,
}

/// What a view is built from: one place, the index folded from the journal, and the head
/// file anchored outside the archive, if there is one.
pub struct ViewSource<'a> {
    /// The place whose copies are cloned; the view lies on the same file system.
    pub place: &'a FolderPlace,
    /// The index folded from the journal.
    pub index: &'a Index,
    /// The anchored head file.
    pub head: Option<&'a HeadFile>,
}

/// How a view is built.
pub struct ViewSpec<'a> {
    /// The views folder, shared with people; the share lock lies here.
    pub root: &'a Path,
    /// The naming rule.
    pub naming: NamingRule,
    /// Copies where reflinks are refused, if a person allowed them.
    pub copying: CopyPermission,
    /// Labels for [`NamingRule::Labels`].
    pub labels: Option<&'a dyn LabelSource>,
}

/// What a rebuild did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ViewReport {
    /// The generation switched in.
    pub generation: u64,
    /// Objects shown.
    pub shown: u64,
    /// Of those, clones by reflink.
    pub cloned: u64,
    /// Of those, full copies a person allowed.
    pub copied: u64,
    /// Objects hidden because a correction retired them.
    pub retired_hidden: u64,
    /// Objects hidden because a person withdrew them.
    pub withdrawn_hidden: u64,
    /// Current objects with no verified copy at this place.
    pub not_here: u64,
    /// Copies at the place the journal does not account for: counted, never shown.
    pub unaccounted: u64,
    /// The first of their folders.
    pub unaccounted_examples: Vec<String>,
    /// Names taken already, given the id as a suffix.
    pub suffixed: u64,
    /// Objects the rule gave no usable name, shown by id.
    pub unnamed: u64,
}

/// Builds a new tree and switches it in. The lock must be held; it is confirmed before the
/// switch and renewed on its period while the tree is filled. On any error the new tree is
/// removed and the view people see is left as it was.
///
/// # Errors
/// [`ViewError::JournalMissing`] when the place holds no journal record but signs of one
/// exist; [`ViewError::ReflinkRefused`] when a reflink is refused and copying was not allowed;
/// [`ViewError::Lock`] when the lock does not hold; others as their names say.
pub fn rebuild_view(
    spec: &ViewSpec<'_>,
    source: &ViewSource<'_>,
    lock: &mut ShareLock,
) -> Result<ViewReport, ViewError> {
    lock.confirm()?;
    if matches!(spec.naming, NamingRule::Labels { .. }) && spec.labels.is_none() {
        return Err(ViewError::NoLabels);
    }
    journal_present(source)?;
    let current = current_generation(spec.root)?;
    let (generation, tree) = fresh_tree(spec.root, current)?;
    let filled = fill(spec, source, &tree, lock).and_then(|mut report| {
        count_unaccounted(source, &mut report)?;
        switch_to(spec.root, generation, lock)?;
        report.generation = generation;
        Ok(report)
    });
    match filled {
        Ok(report) => {
            if let Some(old) = current {
                remove_tree(&tree_path(spec.root, old))?;
            }
            Ok(report)
        }
        Err(error) => {
            remove_tree(&tree)?;
            Err(error)
        }
    }
}

/// Stops with [`ViewError::JournalMissing`] when the place holds no journal record and any
/// sign of a journal exists.
fn journal_present(source: &ViewSource<'_>) -> Result<(), ViewError> {
    let journal = Prefix::new(JOURNAL_FOLDER).map_err(PlaceError::InvalidKey)?;
    if first_key(source.place, &journal)?.is_some() {
        return Ok(());
    }
    let mut signs = Vec::new();
    if source.head.is_some_and(HeadFile::exists) {
        signs.push(JournalSign::HeadFile);
    }
    if source.place.root().join(JOURNAL_FOLDER).exists() {
        signs.push(JournalSign::JournalFolder);
    }
    if has_object_folders(source.place)? {
        signs.push(JournalSign::ObjectFolders);
    }
    if !source.index.is_empty() {
        signs.push(JournalSign::IndexObjects);
    }
    if signs.is_empty() {
        return Ok(());
    }
    Err(ViewError::JournalMissing { signs })
}

/// The first key under `prefix`, if any.
fn first_key(place: &FolderPlace, prefix: &Prefix) -> Result<Option<String>, ViewError> {
    let mut found = None;
    let _end = place.list(prefix, &mut |listed: Listed| {
        found = Some(listed.key.as_str().to_owned());
        ControlFlow::Break(())
    })?;
    Ok(found)
}

/// True when the place holds any object's sidecar.
fn has_object_folders(place: &FolderPlace) -> Result<bool, ViewError> {
    let mut found = false;
    let _end = place.list(&Prefix::root(), &mut |listed: Listed| {
        found = listed.key.as_str().ends_with(SIDECAR_FILE);
        if found {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })?;
    Ok(found)
}

/// Fills `tree` with every current object verified at the place.
fn fill(
    spec: &ViewSpec<'_>,
    source: &ViewSource<'_>,
    tree: &Path,
    lock: &mut ShareLock,
) -> Result<ViewReport, ViewError> {
    let mut report = ViewReport::default();
    let mut names = Names::default();
    let here = PlaceId(source.place.id().0);
    for object in source.index.objects() {
        let _renewed = lock.renew_if_due()?;
        let Some(record) = source.index.record(object)? else {
            continue;
        };
        if !counts_shown(&record, here, &mut report) {
            continue;
        }
        let wanted = wanted_name(spec, source.place, object)?;
        let (path, naming) = names.place(object, wanted);
        match naming {
            Naming::AsRuled => {}
            Naming::Suffixed => report.suffixed = report.suffixed.saturating_add(1),
            Naming::Unnamed => report.unnamed = report.unnamed.saturating_add(1),
        }
        let destination = tree.join(&path);
        lay(
            (spec.copying, source.place),
            object,
            &destination,
            &mut report,
        )?;
        report.shown = report.shown.saturating_add(1);
    }
    Ok(report)
}

/// True when the object is shown; otherwise counts why not.
fn counts_shown(record: &ObjectRecord, here: PlaceId, report: &mut ViewReport) -> bool {
    if record.superseded_by.is_some() {
        report.retired_hidden = report.retired_hidden.saturating_add(1);
        return false;
    }
    if record.withdrawn {
        report.withdrawn_hidden = report.withdrawn_hidden.saturating_add(1);
        return false;
    }
    if !matches!(record.copy_at(here), Some(CopyState::Verified { .. })) {
        report.not_here = report.not_here.saturating_add(1);
        return false;
    }
    true
}

/// The path the rule wants for `object`, from its manifest at the place.
fn wanted_name(
    spec: &ViewSpec<'_>,
    place: &FolderPlace,
    object: ObjectId,
) -> Result<Option<String>, ViewError> {
    let manifest = match native::read_object(place, &smriti_layout::ObjectId(object.0))? {
        ObjectState::Committed(manifest) => manifest,
        ObjectState::Unfinished | ObjectState::Absent => return Ok(None),
    };
    let names = (manifest.names.as_slice(), manifest.origin.as_str());
    Ok(wanted_path(&spec.naming, object, names, spec.labels))
}

/// Puts one object at `destination`: a reflink, or a full copy if a person allowed it.
fn lay(
    (copying, place): (CopyPermission, &FolderPlace),
    object: ObjectId,
    destination: &Path,
    report: &mut ViewReport,
) -> Result<(), ViewError> {
    if let Some(folder) = destination.parent() {
        fs::create_dir_all(folder).map_err(ViewError::io("create view folder"))?;
    }
    let key = native::content_key(&smriti_layout::ObjectId(object.0))?;
    let (reason, os_code) = match place.clone_to(&key, destination) {
        Ok(_cloned) => {
            report.cloned = report.cloned.saturating_add(1);
            return Ok(());
        }
        Err(PlaceError::CloneRefused { reason, os_code }) => (reason, os_code),
        Err(error) => return Err(ViewError::Place(error)),
    };
    if copying == CopyPermission::CopyAllowed && file_system_refused(reason) {
        copy_whole(place, &key, destination)?;
        report.copied = report.copied.saturating_add(1);
        return Ok(());
    }
    Err(ViewError::ReflinkRefused {
        object,
        reason,
        os_code,
    })
}

/// True when the file system itself refused to share extents: the only refusals a full copy
/// may stand in for, and only when a person allowed it.
fn file_system_refused(reason: CloneRefusal) -> bool {
    match reason {
        CloneRefusal::NotSupported
        | CloneRefusal::CrossDevice
        | CloneRefusal::Invalid
        | CloneRefusal::NotOnThisPlatform
        | CloneRefusal::Other => true,
        CloneRefusal::DestinationExists
        | CloneRefusal::DestinationInsidePlace
        | CloneRefusal::NoDestinationFolder
        | CloneRefusal::NotByThisPlace => false,
        _ => false,
    }
}

/// A full copy, made only because a person allowed it.
fn copy_whole(place: &FolderPlace, key: &smriti_store::Key, to: &Path) -> Result<(), ViewError> {
    let mut reader = place.get(key)?;
    let mut file = File::create_new(to).map_err(ViewError::io("create copy"))?;
    let _count = io::copy(&mut reader, &mut file).map_err(ViewError::io("copy"))?;
    file.sync_all().map_err(ViewError::io("flush copy"))
}

/// Counts the copies at the place whose object the index does not know.
fn count_unaccounted(source: &ViewSource<'_>, report: &mut ViewReport) -> Result<(), ViewError> {
    let known: BTreeSet<String> = source
        .index
        .objects()
        .map(|object| native::object_folder(&smriti_layout::ObjectId(object.0)))
        .collect();
    let suffix = format!("/{SIDECAR_FILE}");
    let _end = source.place.list(&Prefix::root(), &mut |listed: Listed| {
        if let Some(folder) = listed.key.as_str().strip_suffix(&suffix)
            && !known.contains(folder)
        {
            report.unaccounted = report.unaccounted.saturating_add(1);
            if report.unaccounted_examples.len() < EXAMPLES_MAX {
                report.unaccounted_examples.push(folder.to_owned());
            }
        }
        ControlFlow::Continue(())
    })?;
    Ok(())
}
