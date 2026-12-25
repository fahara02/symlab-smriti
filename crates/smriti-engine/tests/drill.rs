#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity,
    clippy::too_many_lines,
    dead_code
)]
//! The restore drill end to end: an engine keeps an invented tree at three folder places and a
//! sealed fourth place; the drill draws by a seed, restores from every place, signs its record,
//! keeps it beside the journal, and the record verifies offline; damage, loss and tampering
//! are reported by type.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use smriti_engine::drill::{
    DrillFailure, DrillKey, DrillRecord, DrillRequest, DrillSource, DrillVerifyError, Outcome,
    RebuildMatch, Selection, Verdict, read_drill_records, sign_record, verify_drill,
};
use smriti_engine::{Engine, ManualHostClock, SystemHostClock};
use smriti_layout::generator::{InventedChecker, invented_config};
use smriti_store::sha256_bytes;
use smriti_store::{FolderPlace, FolderSetup, Place, PlaceId, PlaceLocation, SealKey, SealedPlace};
use support::*;

fn engine_with_tree(work: &Path) -> Engine {
    let (root, _summary) = tree(work, "tree", plain(11, 24));
    let config = three_places(work);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let _adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    engine
}

struct Fixture {
    work: PathBuf,
    engine: Engine,
    key: DrillKey,
    scratch: PathBuf,
    clock: ManualHostClock,
}

impl Fixture {
    fn new(label: &str) -> Fixture {
        let work = fresh_folder(label);
        let engine = engine_with_tree(&work);
        let key = DrillKey::write_new(&work.join("drill.key")).unwrap();
        let scratch = work.join("scratch");
        fs::create_dir(&scratch).unwrap();
        Fixture {
            work,
            engine,
            key,
            scratch,
            clock: ManualHostClock::new(1_000),
        }
    }

    fn request<'a>(
        &'a self,
        selection: Selection,
        extra: Vec<DrillSource<'a>>,
    ) -> DrillRequest<'a> {
        DrillRequest {
            selection,
            scratch: &self.scratch,
            key: &self.key,
            extra,
            clock: &self.clock,
        }
    }
}

// covers: REQ-DRILL-001, REQ-DRILL-002, REQ-DRILL-003
#[test]
fn a_seeded_drill_proves_every_place_restorable_and_verifies_offline() {
    let fixture = Fixture::new("drill-proved");
    let (engine, key, scratch) = (&fixture.engine, &fixture.key, &fixture.scratch);
    let selection = Selection::Seeded { seed: 9, count: 5 };
    let signed = engine
        .drill(fixture.request(selection.clone(), Vec::new()))
        .unwrap();
    let record = verify_drill(&signed.bytes, &key.public()).unwrap();
    assert_eq!(record, signed.record);
    assert_eq!(record.objects.len(), 5);
    assert_eq!(record.places.len(), 3);
    assert_eq!(record.results.len(), 15);
    assert!(
        record
            .results
            .iter()
            .all(|result| result.outcome == Outcome::Restored)
    );
    assert!(
        record
            .verdicts
            .iter()
            .all(|v| v.verdict == Verdict::ProvedRestorable)
    );
    let head = engine.archive().head().unwrap();
    assert_eq!(record.journal_head.unwrap().number, head.number.0);
    assert_eq!(
        fs::read_dir(scratch).unwrap().count(),
        0,
        "scratch left empty"
    );
    for n in 1..=3 {
        let kept = read_drill_records(engine.place(place(n)).unwrap()).unwrap();
        assert_eq!(kept, vec![signed.bytes.clone()], "kept at place {n}");
    }
    let again = engine
        .drill(fixture.request(selection, Vec::new()))
        .unwrap();
    assert_eq!(
        again.record.objects, record.objects,
        "same seed, same sample"
    );
    eprintln!("{}", String::from_utf8_lossy(&signed.bytes));
}

/// A fourth place, sealed, holding a copy of each drawn object.
fn sealed_place(work: &Path, record: &DrillRecord, engine: &Engine) -> SealedPlace<FolderPlace> {
    let root = work.join("sealed");
    fs::create_dir(&root).unwrap();
    let folder = FolderPlace::create(&root, PlaceId([0x44; 16]), FolderSetup::new(1)).unwrap();
    let key_file = work.join("seal.key");
    smriti_store::write_new_key_file(&key_file).unwrap();
    let key = SealKey::load(&key_file, PlaceLocation::Folder(&root)).unwrap();
    let sealed = SealedPlace::new(folder, key);
    for object in &record.objects {
        let content = smriti_layout::native::content_key(object).unwrap();
        let mut reader = engine.place(place(1)).unwrap().get(&content).unwrap();
        let _receipt = sealed.put_new(&content, &mut reader).unwrap();
    }
    sealed
}

// covers: REQ-DRILL-004
#[test]
fn damage_loss_and_an_unknown_object_are_typed_results_and_a_sealed_place_is_proved() {
    let fixture = Fixture::new("drill-damage");
    let (engine, key, work) = (&fixture.engine, &fixture.key, &fixture.work);
    let selection = Selection::Seeded { seed: 3, count: 4 };
    let first = engine
        .drill(fixture.request(selection.clone(), Vec::new()))
        .unwrap();
    let damaged = smriti_core::ObjectId(first.record.objects[0].0);
    let lost = smriti_core::ObjectId(first.record.objects[1].0);
    let damaged_path = content_path(&work.join("place-2"), damaged);
    fs::remove_file(&damaged_path).unwrap();
    fs::write(&damaged_path, b"bytes changed behind the archive's back").unwrap();
    fs::remove_file(content_path(&work.join("place-3"), lost)).unwrap();
    let sealed = sealed_place(work, &first.record, engine);
    let extra = vec![DrillSource { place: &sealed }];
    let signed = engine.drill(fixture.request(selection, extra)).unwrap();
    let record = verify_drill(&signed.bytes, &key.public()).unwrap();
    let verdict = |n: usize| record.verdicts[n].verdict;
    assert_eq!(verdict(0), Verdict::ProvedRestorable);
    assert_eq!(verdict(1), Verdict::NotProved);
    assert_eq!(verdict(2), Verdict::NotProved);
    assert_eq!(verdict(3), Verdict::ProvedRestorable, "the sealed place");
    let outcome = |object: smriti_core::ObjectId, n: usize| {
        record
            .results
            .iter()
            .find(|r| r.object.0 == object.0 && r.place == record.places[n])
            .unwrap()
            .outcome
    };
    assert_eq!(outcome(damaged, 1), Outcome::Damaged);
    assert_eq!(outcome(lost, 2), Outcome::Missing);
    let unknown = smriti_layout::ObjectId([0x5a; 32]);
    let chosen = engine
        .drill(fixture.request(Selection::Chosen(vec![unknown]), Vec::new()))
        .unwrap();
    assert!(
        chosen
            .record
            .results
            .iter()
            .all(|r| r.outcome == Outcome::Missing)
    );
    assert!(
        chosen
            .record
            .verdicts
            .iter()
            .all(|v| v.verdict == Verdict::NotProved)
    );
    let verified = verify_drill(&chosen.bytes, &key.public()).unwrap();
    assert_eq!(verified.selection, Selection::Chosen(vec![unknown]));
}

// covers: REQ-DRILL-005
#[test]
fn a_changed_or_falsely_signed_record_does_not_verify() {
    let fixture = Fixture::new("drill-tamper");
    let (engine, key, work) = (&fixture.engine, &fixture.key, &fixture.work);
    let signed = engine
        .drill(fixture.request(Selection::Seeded { seed: 1, count: 3 }, Vec::new()))
        .unwrap();
    let text = String::from_utf8(signed.bytes.clone()).unwrap();
    let edited = text.replacen("restored", "missing", 1);
    assert_eq!(
        verify_drill(edited.as_bytes(), &key.public()),
        Err(DrillVerifyError::BadSignature)
    );
    let other = DrillKey::write_new(&work.join("other.key")).unwrap();
    assert_eq!(
        verify_drill(&signed.bytes, &other.public()),
        Err(DrillVerifyError::WrongSigner)
    );
    let mut boastful = signed.record.clone();
    boastful.results[0].outcome = Outcome::Failed(DrillFailure::Io);
    let resigned = sign_record(&boastful, key);
    assert_eq!(
        verify_drill(&resigned, &key.public()),
        Err(DrillVerifyError::VerdictsDisagree)
    );
    assert_eq!(
        verify_drill(b"not a record", &key.public()),
        Err(DrillVerifyError::NotARecord)
    );
}

/// Copies the folder `from` to the new folder `to`, walked with a list: a disk taken out and
/// attached at another path.
fn copy_tree(from: &Path, to: &Path) {
    let mut waiting = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, target)) = waiting.pop() {
        fs::create_dir_all(&target).unwrap();
        for entry in fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            let destination = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                waiting.push((entry.path(), destination));
            } else {
                let _bytes = fs::copy(entry.path(), destination).unwrap();
            }
        }
    }
}

// covers: REQ-DRILL-006
#[test]
fn a_rebuild_drill_makes_the_index_again_from_the_places_alone_into_an_empty_home() {
    let fixture = Fixture::new("drill-rebuild");
    let (engine, key, work) = (&fixture.engine, &fixture.key, &fixture.work);
    // A volume taken out and attached elsewhere: known by the id written on it.
    let volume = work.join("volume-attached-elsewhere");
    copy_tree(&work.join("place-3"), &volume);
    let moved = FolderPlace::open(&volume, FolderSetup::new(0)).unwrap();
    assert_eq!(moved.id(), engine.place(place(3)).unwrap().id());
    let first = FolderPlace::open(&work.join("place-1"), FolderSetup::new(0)).unwrap();
    let home = work.join("new-home");
    fs::create_dir(&home).unwrap();
    let places: [&dyn Place; 2] = [&first, &moved];
    let record = engine.rebuild_drill(&places, &home, key).unwrap();
    let report = record.rebuild.unwrap();
    eprintln!("rebuild drill: {report:?}");
    assert_eq!(report.matched, RebuildMatch::Matched);
    assert_eq!(report.objects, u64::try_from(engine.index().len()).unwrap());
    assert_eq!(
        report.index_bytes,
        u64::try_from(engine.index().bytes().len()).unwrap()
    );
    assert_eq!(record.places.len(), 2);
    let kept = read_drill_records(engine.place(place(1)).unwrap()).unwrap();
    let signed = kept
        .iter()
        .find(|bytes| {
            verify_drill(bytes, &key.public())
                .unwrap()
                .rebuild
                .is_some()
        })
        .unwrap();
    assert_eq!(verify_drill(signed, &key.public()).unwrap(), record);
    let written = fs::read(home.join(smriti_engine::drill::REBUILT_INDEX_FILE)).unwrap();
    assert_eq!(
        sha256_bytes(&written),
        sha256_bytes(&engine.index().bytes())
    );
    let only_volume: [&dyn Place; 1] = [&moved];
    let other_home = work.join("other-home");
    fs::create_dir(&other_home).unwrap();
    let alone = engine
        .rebuild_drill(&only_volume, &other_home, key)
        .unwrap();
    assert_eq!(
        alone.rebuild.unwrap().matched,
        RebuildMatch::Matched,
        "the volume alone"
    );
    let refused = engine.rebuild_drill(&places, &home, key);
    assert!(refused.is_err(), "a home that is not empty is refused");
}
