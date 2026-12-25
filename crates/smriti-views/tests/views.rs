//! People's views on real folder places. Where the test folder cannot share extents, the
//! refusal is checked; with copying allowed by a person, the tree is checked: current objects
//! shown by their original names, retired and withdrawn ones hidden, copies the journal does
//! not account for counted and never shown, a place with signs of a journal but no record
//! refused, a whole switch, a failed or unguarded rebuild leaving the old view as it was.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    clippy::print_stderr,
    clippy::excessive_nesting,
    missing_docs,
    unused_results
)]

mod support;

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use smriti_core::{Correction, Decision, ObjectId};
use smriti_engine::{Engine, HeadFile};
use smriti_layout::native::{self, manifest::ObjectManifest};
use smriti_store::{Capability, FolderPlace, FolderSetup, Place, PlaceId, sha256_bytes};
use smriti_views::{
    CURRENT_LINK, CopyPermission, JournalSign, LOCK_FILE, LabelSource, LockError, LockOwner,
    LockTiming, NamingRule, ShareLock, TREES_FOLDER, ViewError, ViewSource, ViewSpec,
    current_generation, rebuild_view,
};
use support::*;

fn held_lock(root: &Path, host: &str) -> ShareLock {
    fs::create_dir_all(root).unwrap();
    let owner = LockOwner {
        host: host.to_owned(),
        run: format!("{host}-run"),
    };
    let clock = Box::new(smriti_engine::SystemHostClock::new());
    let mut lock = ShareLock::new(root, owner, LockTiming::default(), clock).unwrap();
    lock.acquire().unwrap();
    lock
}

fn spec(root: &Path, copying: CopyPermission) -> ViewSpec<'_> {
    ViewSpec {
        root,
        naming: NamingRule::OriginalNames,
        copying,
        labels: None,
    }
}

fn first_place(engine: &Engine) -> &FolderPlace {
    engine
        .place(smriti_core::PlaceId(support_place_one()))
        .unwrap()
}

fn support_place_one() -> [u8; 16] {
    [0x70, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]
}

fn reflinks(place: &FolderPlace) -> bool {
    place.probe().unwrap().reflink == Capability::Yes
}

/// Every file below `current`, relative, sorted.
fn shown(root: &Path) -> Vec<String> {
    let base = root.join(CURRENT_LINK);
    let mut found = Vec::new();
    let mut stack = vec![base.clone()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let relative = path.strip_prefix(&base).unwrap();
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// An archive of four objects: one retired by a correction, one withdrawn.
fn corrected_archive(label: &str) -> (PathBuf, Engine, [ObjectId; 4]) {
    let work = fresh_folder(label);
    let (mut engine, _config) = archive(&work);
    let first = offer(&mut engine, &work, "lot-1/reading-a", b"first reading");
    let second = offer(&mut engine, &work, "lot-1/reading-b", b"second reading");
    let other = offer(
        &mut engine,
        &work,
        "lot-2/notes",
        b"notes of the second lot",
    );
    let gone = offer(&mut engine, &work, "lot-2/draft", b"a draft withdrawn");
    let correction = Correction {
        retired: first,
        by: second,
        who: "keeper-one".to_owned(),
        why: "reading b replaces reading a".to_owned(),
    };
    engine.correct(correction).unwrap();
    engine.decide(Decision::Withdraw { object: gone }).unwrap();
    (work, engine, [first, second, other, gone])
}

// covers: REQ-VIEW-004
#[test]
fn a_refused_reflink_stops_typed_and_nothing_is_copied() {
    let (work, engine, _objects) = corrected_archive("view-refused");
    let place = first_place(&engine);
    if reflinks(place) {
        eprintln!("this file system shares extents; the refusal is not seen here");
        return;
    }
    let root = work.join("views");
    let mut lock = held_lock(&root, "host-a");
    let source = ViewSource {
        place,
        index: engine.index(),
        head: None,
    };
    let refused = rebuild_view(
        &spec(&root, CopyPermission::ReflinkOnly),
        &source,
        &mut lock,
    );
    assert!(
        matches!(refused, Err(ViewError::ReflinkRefused { .. })),
        "{refused:?}"
    );
    assert_eq!(current_generation(&root).unwrap(), None);
    assert_eq!(fs::read_dir(root.join(TREES_FOLDER)).unwrap().count(), 0);
}

// covers: REQ-VIEW-001, REQ-VIEW-002, REQ-VIEW-005
#[test]
fn the_view_shows_current_objects_by_name_and_hides_retired_and_withdrawn() {
    let (work, engine, _objects) = corrected_archive("view-shown");
    let root = work.join("views");
    let mut lock = held_lock(&root, "host-a");
    let source = ViewSource {
        place: first_place(&engine),
        index: engine.index(),
        head: None,
    };
    let report = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    )
    .unwrap();
    assert_eq!(shown(&root), vec!["lot-1/reading-b", "lot-2/notes"]);
    assert_eq!(report.shown, 2);
    assert_eq!(report.cloned + report.copied, 2);
    assert_eq!((report.retired_hidden, report.withdrawn_hidden), (1, 1));
    assert_eq!(report.unaccounted, 0);
    let read = fs::read(root.join(CURRENT_LINK).join("lot-1/reading-b")).unwrap();
    assert_eq!(read, b"second reading");
}

// covers: REQ-VIEW-003
#[test]
fn copies_the_journal_does_not_account_for_are_counted_and_never_shown() {
    let (work, engine, _objects) = corrected_archive("view-unaccounted");
    let place = first_place(&engine);
    let stray = b"a copy whose records were lost";
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(sha256_bytes(stray)),
        size: stray.len() as u64,
        origin: "elsewhere".to_owned(),
        names: vec!["lot-3/stray".to_owned()],
        ..ObjectManifest::default()
    };
    native::put_object(place, &manifest, &mut &stray[..]).unwrap();
    let root = work.join("views");
    let mut lock = held_lock(&root, "host-a");
    let source = ViewSource {
        place,
        index: engine.index(),
        head: None,
    };
    let report = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    )
    .unwrap();
    assert_eq!(report.unaccounted, 1);
    assert_eq!(report.unaccounted_examples.len(), 1);
    assert!(!shown(&root).iter().any(|path| path.contains("lot-3")));
}

// covers: REQ-VIEW-006
#[test]
fn a_place_with_signs_of_a_journal_but_no_record_stops_journal_missing() {
    let work = fresh_folder("view-missing");
    let root_of_place = work.join("place");
    fs::create_dir_all(&root_of_place).unwrap();
    let place = FolderPlace::create(&root_of_place, PlaceId([5; 16]), FolderSetup::new(1)).unwrap();
    let index = smriti_engine::Index::default();
    let root = work.join("views");
    let mut lock = held_lock(&root, "host-a");
    // No journal and no sign: an empty view.
    let source = ViewSource {
        place: &place,
        index: &index,
        head: None,
    };
    let report = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    )
    .unwrap();
    assert_eq!(report.shown, 0);
    // Bare object files and a head file beside the archive, but no journal record.
    let bytes = b"bare file";
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(sha256_bytes(bytes)),
        size: bytes.len() as u64,
        names: vec!["bare".to_owned()],
        ..ObjectManifest::default()
    };
    native::put_object(&place, &manifest, &mut &bytes[..]).unwrap();
    let head_path = work.join("head");
    fs::write(&head_path, b"smriti-journal-head 1\n").unwrap();
    let head = HeadFile::new(&head_path);
    let source = ViewSource {
        place: &place,
        index: &index,
        head: Some(&head),
    };
    let missing = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    );
    match missing {
        Err(ViewError::JournalMissing { signs }) => {
            assert_eq!(
                signs,
                vec![JournalSign::HeadFile, JournalSign::ObjectFolders]
            );
        }
        other => panic!("{other:?}"),
    }
}

/// Labels that steal the share lock the first time they are asked, as another engine would.
struct Thief {
    root: PathBuf,
    done: RefCell<bool>,
}

impl LabelSource for Thief {
    fn labels(&self, _object: ObjectId) -> Vec<(String, String)> {
        if !self.done.replace(true) {
            fs::remove_file(self.root.join(LOCK_FILE)).unwrap();
            let _other = held_lock(&self.root, "host-b");
        }
        vec![("lot".to_owned(), "by-label".to_owned())]
    }
}

// covers: REQ-VIEW-008, REQ-LOCK-006, REQ-VIEW-007
#[test]
fn a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view() {
    let (work, engine, _objects) = corrected_archive("view-switch");
    let root = work.join("views");
    let mut lock = held_lock(&root, "host-a");
    let source = ViewSource {
        place: first_place(&engine),
        index: engine.index(),
        head: None,
    };
    let first = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    )
    .unwrap();
    let before = shown(&root);
    let thief = Thief {
        root: root.clone(),
        done: RefCell::new(false),
    };
    let labelled = ViewSpec {
        root: &root,
        naming: NamingRule::Labels {
            keys: vec!["lot".to_owned()],
        },
        copying: CopyPermission::CopyAllowed,
        labels: Some(&thief),
    };
    let lost = rebuild_view(&labelled, &source, &mut lock);
    assert!(
        matches!(lost, Err(ViewError::Lock(LockError::Lost { .. }))),
        "{lost:?}"
    );
    assert_eq!(current_generation(&root).unwrap(), Some(first.generation));
    assert_eq!(shown(&root), before);
    assert_eq!(fs::read_dir(root.join(TREES_FOLDER)).unwrap().count(), 1);
    // The other engine holds the lock now; it rebuilds, by labels, and the old tree goes.
    let mut other = held_lock(&root, "host-b");
    let labelled = ViewSpec {
        labels: Some(&Plain),
        ..labelled
    };
    let second = rebuild_view(&labelled, &source, &mut other).unwrap();
    assert_eq!(second.generation, first.generation + 1);
    assert_eq!(shown(&root), vec!["by-label/notes", "by-label/reading-b"]);
    assert_eq!(fs::read_dir(root.join(TREES_FOLDER)).unwrap().count(), 1);
    // The engine without the lock cannot switch.
    let refused = rebuild_view(
        &spec(&root, CopyPermission::CopyAllowed),
        &source,
        &mut lock,
    );
    assert!(matches!(refused, Err(ViewError::Lock(_))), "{refused:?}");
}

struct Plain;

impl LabelSource for Plain {
    fn labels(&self, _object: ObjectId) -> Vec<(String, String)> {
        vec![("lot".to_owned(), "by-label".to_owned())]
    }
}
