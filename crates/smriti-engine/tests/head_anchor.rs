//! The journal's head anchored outside the archive: it follows every commit; a journal behind
//! it, missing its record, or of another chain is refused before anything is written, with the
//! situation and its choices; a person's allowed choice resolves it, a stale or disallowed one
//! is refused.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    clippy::excessive_nesting,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use smriti_engine::{
    Engine, EngineConfig, EngineError, HeadChoice, HeadFile, HeadMark, HeadRead, HeadResolution,
    HeadSituation, HeadStanding, Offer, SystemHostClock, check_head, record_key, resolve_head,
};
use smriti_layout::native::manifest::ObjectManifest;
use smriti_store::sha256_bytes;
use support::*;

fn offer(engine: &mut Engine, work: &Path, name: &str, bytes: &[u8]) {
    let folder = work.join("incoming");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    fs::write(&path, bytes).unwrap();
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(sha256_bytes(bytes)),
        size: bytes.len() as u64,
        origin: "incoming".to_owned(),
        names: vec![name.to_owned()],
        ..ObjectManifest::default()
    };
    engine.offer(Offer { path, manifest }).unwrap();
    engine.run_until_idle().unwrap();
}

fn anchored(config: &EngineConfig, head: &Path) -> Result<Engine, EngineError> {
    Engine::open_anchored(config, Box::new(SystemHostClock::new()), head)
}

fn mark(head: &Path) -> HeadMark {
    match HeadFile::new(head).read().unwrap() {
        HeadRead::Mark(mark) => mark,
        other => panic!("no mark: {other:?}"),
    }
}

fn situation(result: Result<Engine, EngineError>) -> HeadSituation {
    match result {
        Err(EngineError::Head(situation)) => *situation,
        Err(other) => panic!("expected a head situation, got {other}"),
        Ok(_) => panic!("expected a head situation, the engine opened"),
    }
}

/// The record files of `mark` at every place of `config`.
fn record_paths(config: &EngineConfig, mark: &HeadMark) -> Vec<PathBuf> {
    let key = record_key(mark.number, mark.writer).unwrap();
    config
        .places
        .iter()
        .map(|spec| {
            let mut path = spec.root.clone();
            path.extend(key.components());
            path
        })
        .collect()
}

/// An archive with two objects, closed, its head beside it.
fn archive_with_head(label: &str) -> (PathBuf, EngineConfig, PathBuf) {
    let work = fresh_folder(label);
    let config = three_places(&work);
    let head = work.join("head");
    let mut engine = anchored(&config, &head).unwrap();
    offer(&mut engine, &work, "a", b"first lot");
    offer(&mut engine, &work, "b", b"second lot");
    engine.close().unwrap();
    (work, config, head)
}

// covers: REQ-HEAD-001
#[test]
fn the_head_follows_every_commit_and_a_matching_journal_opens() {
    let (work, config, head) = archive_with_head("head-follow");
    let file = HeadFile::new(&head);
    let standing = check_head(&config.places, &file).unwrap();
    assert_eq!(standing, HeadStanding::Matches(mark(&head)));
    let before = mark(&head);
    let mut engine = anchored(&config, &head).unwrap();
    offer(&mut engine, &work, "c", b"third lot");
    let after = mark(&head);
    assert!(after.number > before.number, "{before:?} then {after:?}");
    let standing = check_head(&config.places, &file).unwrap();
    assert_eq!(standing, HeadStanding::Matches(after));
    drop(engine);
}

// covers: REQ-HEAD-002, REQ-HEAD-005
#[test]
fn a_journal_behind_the_head_is_refused_and_a_person_chooses() {
    let (_work, config, head) = archive_with_head("head-behind");
    let anchored_mark = mark(&head);
    for path in record_paths(&config, &anchored_mark) {
        fs::remove_file(path).unwrap();
    }
    let seen = situation(anchored(&config, &head));
    let HeadSituation::JournalBehind { head: was, journal } = seen else {
        panic!("{seen:?}");
    };
    assert_eq!(was, anchored_mark);
    assert!(journal.unwrap().number < anchored_mark.number);
    assert!(seen.choices().contains(&HeadChoice::RestoreJournal));
    let file = HeadFile::new(&head);
    let refused = resolve_head(&config.places, &file, &seen, HeadChoice::RestoreHeadFile);
    assert!(matches!(
        refused,
        Err(EngineError::HeadChoiceNotAllowed { .. })
    ));
    // Nothing was written while refused: the head is as it was.
    assert_eq!(mark(&head), anchored_mark);
    let later = resolve_head(&config.places, &file, &seen, HeadChoice::RestoreJournal).unwrap();
    assert_eq!(
        later,
        HeadResolution::DoThenOpen(HeadChoice::RestoreJournal)
    );
    let done = resolve_head(&config.places, &file, &seen, HeadChoice::AcceptJournal).unwrap();
    assert_eq!(done, HeadResolution::ReAnchored(journal));
    let stale = resolve_head(&config.places, &file, &seen, HeadChoice::AcceptJournal);
    assert!(matches!(
        stale,
        Err(EngineError::HeadChanged { now: None, .. })
    ));
    anchored(&config, &head).unwrap();
}

// covers: REQ-HEAD-003
#[test]
fn another_chain_under_the_same_names_is_refused() {
    let (_work, config, head) = archive_with_head("head-chain");
    let (_other_work, other, _other_head) = archive_with_head("head-chain-other");
    // The other archive's places hold the same names (same writer) with other content: the
    // anchored record is there with another hash.
    let other_config = EngineConfig {
        home: config.home.clone(),
        ..other
    };
    let seen = situation(anchored(&other_config, &head));
    assert!(
        matches!(seen, HeadSituation::DifferentChain { head: was, .. } if was == mark(&head)),
        "{seen:?}"
    );
    assert!(seen.choices().contains(&HeadChoice::OpenOtherArchive));
}

// covers: REQ-HEAD-002
#[test]
fn a_missing_anchored_record_below_newer_ones_is_refused() {
    let (work, config, head) = archive_with_head("head-hole");
    let anchored_mark = mark(&head);
    // Newer records are written without the head (a run that did not anchor), then the
    // anchored record is lost.
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    offer(&mut engine, &work, "c", b"third lot");
    engine.close().unwrap();
    for path in record_paths(&config, &anchored_mark) {
        fs::remove_file(path).unwrap();
    }
    let seen = situation(anchored(&config, &head));
    assert!(
        matches!(seen, HeadSituation::RecordMissing { .. }),
        "{seen:?}"
    );
}

// covers: REQ-HEAD-004
#[test]
fn a_journal_ahead_of_the_head_opens_and_the_head_catches_up() {
    let (work, config, head) = archive_with_head("head-ahead");
    let before = mark(&head);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    offer(&mut engine, &work, "c", b"third lot");
    engine.close().unwrap();
    let standing = check_head(&config.places, &HeadFile::new(&head)).unwrap();
    assert!(matches!(standing, HeadStanding::Ahead { head: was, .. } if was == before));
    drop(anchored(&config, &head).unwrap());
    assert!(mark(&head).number > before.number);
}

// covers: REQ-HEAD-002
#[test]
fn a_missing_or_unreadable_head_with_a_journal_is_refused() {
    let (_work, config, head) = archive_with_head("head-gone");
    let text = fs::read(&head).unwrap();
    fs::remove_file(&head).unwrap();
    let seen = situation(anchored(&config, &head));
    assert!(
        matches!(seen, HeadSituation::HeadMissing { .. }),
        "{seen:?}"
    );
    let mut edited = text.clone();
    edited[2] ^= 1;
    fs::write(&head, &edited).unwrap();
    let seen = situation(anchored(&config, &head));
    assert!(
        matches!(seen, HeadSituation::HeadUnreadable { journal: Some(_) }),
        "{seen:?}"
    );
    fs::write(&head, &text).unwrap();
    anchored(&config, &head).unwrap();
}
