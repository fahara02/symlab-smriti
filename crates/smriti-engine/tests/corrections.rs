//! Corrections through the engine on real folder places: one object supersedes another, the
//! link is kept both ways, the retired object keeps every copy, and the correction with who and
//! why lives in the journal, so it holds after a rebuild from the files and after a reopen.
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
use std::path::Path;

use smriti_core::{Answer, CopyState, Correction, CorrectionProblem, Fact, ObjectId, Refused};
use smriti_engine::{
    CorrectionRefusal, Engine, EngineError, Offer, SystemHostClock, rebuild_index,
};
use smriti_layout::native::manifest::ObjectManifest;
use smriti_store::sha256_bytes;
use support::*;

/// Writes an invented file below `work/incoming` and offers it.
pub fn offer_bytes(engine: &mut Engine, work: &Path, name: &str, bytes: &[u8]) -> ObjectId {
    let folder = work.join("incoming");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    fs::write(&path, bytes).unwrap();
    let id = sha256_bytes(bytes);
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(id),
        size: bytes.len() as u64,
        origin: "incoming".to_owned(),
        names: vec![format!("lots/{name}")],
        ..ObjectManifest::default()
    };
    let answer = engine.offer(Offer { path, manifest }).unwrap();
    assert!(matches!(answer, Answer::Taken), "{answer:?}");
    engine.run_until_idle().unwrap();
    ObjectId(id)
}

fn correction(retired: ObjectId, by: ObjectId) -> Correction {
    Correction {
        retired,
        by,
        who: "keeper one".to_owned(),
        why: "the second reading replaces the first".to_owned(),
    }
}

fn open(config: &smriti_engine::EngineConfig) -> Engine {
    Engine::open(config, Box::new(SystemHostClock::new())).unwrap()
}

// covers: REQ-CORR-001, REQ-CORR-002, REQ-CORR-003
#[test]
fn a_correction_retires_links_both_ways_and_keeps_every_copy() {
    let work = fresh_folder("correct");
    let config = three_places(&work);
    let mut engine = open(&config);
    let first = offer_bytes(&mut engine, &work, "reading-a", b"first reading of the lot");
    let second = offer_bytes(
        &mut engine,
        &work,
        "reading-b",
        b"second reading of the lot",
    );
    let answer = engine.correct(correction(first, second)).unwrap();
    assert_eq!(answer, Answer::Taken);
    let retired = engine.record(first).unwrap().unwrap();
    let successor = engine.record(second).unwrap().unwrap();
    assert_eq!(retired.superseded_by, Some(second));
    assert!(!retired.is_current());
    assert_eq!(successor.supersedes, vec![first]);
    assert!(successor.is_current());
    for n in 1..=3 {
        assert!(matches!(
            retired.copy_at(place(n)),
            Some(CopyState::Verified { .. })
        ));
        let folder = engine.place(place(n)).unwrap();
        assert_eq!(copy_hash(folder, first), Some(first), "kept at place {n}");
    }
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), engine.index().bytes());
    engine.close().unwrap();
    let engine = open(&config);
    let again = engine.record(first).unwrap().unwrap();
    assert_eq!(again.superseded_by, Some(second));
    assert_eq!(
        engine.record(second).unwrap().unwrap().supersedes,
        vec![first]
    );
}

// covers: REQ-CORR-003
#[test]
fn the_journal_record_names_who_and_why() {
    let work = fresh_folder("correct-who");
    let config = three_places(&work);
    let mut engine = open(&config);
    let first = offer_bytes(&mut engine, &work, "a", b"one");
    let second = offer_bytes(&mut engine, &work, "b", b"two");
    engine.correct(correction(first, second)).unwrap();
    engine.close().unwrap();
    // A fresh archive replays the journal; the correction comes back with its words.
    let mut found = Vec::new();
    let folders: Vec<smriti_store::FolderPlace> = config
        .places
        .iter()
        .map(|spec| {
            smriti_store::FolderPlace::open(&spec.root, smriti_store::FolderSetup::new(0)).unwrap()
        })
        .collect();
    for folder in &folders {
        let journal = folder.root().join(smriti_engine::JOURNAL_FOLDER);
        let mut stack = vec![journal];
        while let Some(path) = stack.pop() {
            for entry in fs::read_dir(&path).unwrap() {
                let entry = entry.unwrap().path();
                if entry.is_dir() {
                    stack.push(entry);
                    continue;
                }
                let bytes = fs::read(&entry).unwrap();
                let sealed =
                    smriti_core::SealedRecord::from_bytes(&bytes, &smriti_engine::Sha256Chain)
                        .unwrap();
                for fact in sealed.record.facts {
                    if let Fact::Corrected(seen) = fact {
                        found.push(seen);
                    }
                }
            }
        }
    }
    assert_eq!(found.len(), 3, "one record at each of three places");
    assert!(found.iter().all(|seen| *seen == correction(first, second)));
}

// covers: REQ-CORR-004
#[test]
fn corrections_the_index_or_the_core_does_not_allow_are_refused_typed() {
    let work = fresh_folder("correct-refuse");
    let mut engine = open(&three_places(&work));
    let first = offer_bytes(&mut engine, &work, "a", b"alpha");
    let second = offer_bytes(&mut engine, &work, "b", b"beta");
    let third = offer_bytes(&mut engine, &work, "c", b"gamma");
    let stranger = ObjectId([0x5e; 32]);
    let refusal = |result: Result<Answer, EngineError>| match result {
        Err(EngineError::Correction(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let unknown = refusal(engine.correct(correction(stranger, first)));
    assert_eq!(unknown, CorrectionRefusal::UnknownRetired(stranger));
    let unknown = refusal(engine.correct(correction(first, stranger)));
    assert_eq!(unknown, CorrectionRefusal::UnknownSuccessor(stranger));
    let same = engine.correct(correction(first, first)).unwrap();
    assert_eq!(
        same,
        Answer::Refused(Refused::Correction(CorrectionProblem::SameObject))
    );
    let mut nobody = correction(first, second);
    nobody.who = String::new();
    let answer = engine.correct(nobody).unwrap();
    assert_eq!(
        answer,
        Answer::Refused(Refused::Correction(CorrectionProblem::NoWho))
    );
    assert_eq!(
        engine.correct(correction(first, second)).unwrap(),
        Answer::Taken
    );
    let again = refusal(engine.correct(correction(first, third)));
    assert_eq!(
        again,
        CorrectionRefusal::AlreadyRetired {
            retired: first,
            by: second
        }
    );
    let backwards = refusal(engine.correct(correction(third, first)));
    assert_eq!(
        backwards,
        CorrectionRefusal::SuccessorRetired {
            successor: first,
            by: second
        }
    );
    assert!(engine.record(third).unwrap().unwrap().is_current());
}

// covers: REQ-CORR-006
#[test]
fn a_revoked_correction_makes_the_object_current_and_lets_it_be_corrected_anew() {
    let work = fresh_folder("revoke");
    let config = three_places(&work);
    let mut engine = open(&config);
    let a = offer_bytes(&mut engine, &work, "reading-a", b"first reading of the lot");
    let b = offer_bytes(
        &mut engine,
        &work,
        "reading-b",
        b"second reading of the lot",
    );
    let c = offer_bytes(&mut engine, &work, "reading-c", b"third reading of the lot");
    assert_eq!(engine.correct(correction(a, b)).unwrap(), Answer::Taken);
    // Only the correction that stands can be revoked.
    let wrong = engine.revoke_correction(correction(a, c));
    assert!(matches!(
        wrong,
        Err(EngineError::Correction(
            CorrectionRefusal::NotStanding { .. }
        ))
    ));
    assert_eq!(
        engine.revoke_correction(correction(a, b)).unwrap(),
        Answer::Taken
    );
    let current = engine.record(a).unwrap().unwrap();
    assert_eq!(current.superseded_by, None);
    assert!(current.is_current());
    assert!(engine.record(b).unwrap().unwrap().supersedes.is_empty());
    assert_eq!(engine.correct(correction(a, c)).unwrap(), Answer::Taken);
    assert_eq!(engine.record(a).unwrap().unwrap().superseded_by, Some(c));
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(
        rebuilt.bytes(),
        engine.index().bytes(),
        "the files give the same links"
    );
    engine.close().unwrap();
    let engine = open(&config);
    assert_eq!(engine.record(a).unwrap().unwrap().superseded_by, Some(c));
    assert_eq!(engine.record(c).unwrap().unwrap().supersedes, vec![a]);
    assert!(engine.record(b).unwrap().unwrap().supersedes.is_empty());
}
