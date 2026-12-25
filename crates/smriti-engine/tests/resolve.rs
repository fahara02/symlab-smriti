//! Disagreements of the journals, resolved through the engine for a person: listed in words,
//! previewed, resolved by name with who decided and why, then reopened with every guarantee.
//! Deferring keeps the rest working; resolving twice is idempotent; the same journals always
//! give the same conflicts, ids and bytes; every kind has a way forward; and random damage at
//! random places always ends in a clean merge after the recommended choices.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::print_stderr,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use smriti_core::{CopyState, Fact, JournalRecord, PlaceId, RecordNo, SealedRecord, Stop, TimeMs};
use smriti_engine::{
    Choice, ChoiceKind, Conflict, ConflictKind, Decider, Engine, EngineConfig, EngineError,
    ManualHostClock, ResolveError, Sha256Chain, conflicts, possible_kinds, preview, rebuild_index,
    resolve,
};
use smriti_layout::generator::{InventedChecker, invented_config};
use support::*;

const START_MS: u64 = 1_800_000_000_000;
const DECIDED_MS: u64 = 1_800_000_500_000;

fn decider(note: &str) -> Decider<'_> {
    Decider {
        who: "a keeper of the archive",
        note,
        at_ms: DECIDED_MS,
    }
}

/// The journal's record files at a place, in order.
fn records(place_root: &Path) -> Vec<PathBuf> {
    let journal = place_root.join("journal");
    let mut found: Vec<PathBuf> = fingerprint(&journal)
        .into_iter()
        .filter(|(path, _, _)| path.extension().is_some_and(|ext| ext == "rec"))
        .map(|(path, _, _)| journal.join(path))
        .collect();
    found.sort();
    found
}

/// The same record file at place `n` (1-based).
fn at_place(config: &EngineConfig, n: usize, file: &Path) -> PathBuf {
    let journal = config.places[0].root.join("journal");
    config.places[n - 1]
        .root
        .join("journal")
        .join(file.strip_prefix(&journal).unwrap())
}

/// Reseals the record at `path` after `change`.
fn forge(path: &Path, change: impl FnOnce(&mut JournalRecord)) -> Vec<u8> {
    let mut sealed = SealedRecord::from_bytes(&fs::read(path).unwrap(), &Sha256Chain).unwrap();
    change(&mut sealed.record);
    let bytes = SealedRecord::seal(sealed.record, &Sha256Chain).to_bytes();
    fs::write(path, &bytes).unwrap();
    bytes
}

fn open(config: &EngineConfig, clock: &ManualHostClock) -> Result<Engine, EngineError> {
    Engine::open(config, Box::new(clock.clone()))
}

/// A tree adopted into three places; the closed index's bytes.
fn filled(work: &Path, config: &EngineConfig, clock: &ManualHostClock, files: u32) -> Vec<u8> {
    let (root, _) = tree(work, "tree", plain(23, files));
    let mut engine = open(config, clock).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    fs::read(engine.close().unwrap()).unwrap()
}

fn adopt_again(engine: &mut Engine, work: &Path) {
    engine
        .adopt_tree(
            &work.join("tree"),
            &invented_config(),
            Some(&InventedChecker),
        )
        .unwrap();
}

/// Every object in the index has an intact, verified copy at all three places.
fn all_kept(engine: &Engine) {
    for object in engine.index().objects().collect::<Vec<_>>() {
        let record = engine.record(object).unwrap().unwrap();
        for n in 1..=3 {
            let state = record.copy_at(place(n));
            assert!(
                matches!(state, Some(CopyState::Verified { .. })),
                "{object:?} at {n}: {record:?}\n{:?}",
                engine.report()
            );
            assert_eq!(
                copy_hash(engine.place(place(n)).unwrap(), object),
                Some(object)
            );
        }
    }
}

/// The closed engine's index equals the one rebuilt from the files.
fn rebuilds(engine: Engine, config: &EngineConfig) {
    let index = engine.close().unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(
        rebuilt.bytes(),
        fs::read(index).unwrap(),
        "rebuilt from the files"
    );
}

fn stopped_record(stop: Stop) -> (u64, PlaceId) {
    match stop {
        Stop::Conflict { number, writer } => (number.0, writer),
        Stop::Gap { writer, missing } => (missing.0, writer),
    }
}

// covers: REQ-ENGINE-008
#[test]
fn two_places_edited_differently_are_listed_previewed_resolved_and_reopened() {
    let work = fresh_folder("conflict");
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    let before = filled(&work, &config, &clock, 30);
    let files = records(&config.places[0].root);
    assert!(files.len() >= 3, "{files:?}");
    let target = files[1].clone();
    forge(&at_place(&config, 1, &target), |record| {
        record.at = TimeMs(record.at.0 + 1)
    });
    forge(&at_place(&config, 2, &target), |record| {
        record.at = TimeMs(record.at.0 + 2)
    });

    let Err(EngineError::Stopped(stop)) = open(&config, &clock) else {
        panic!("the opening did not stop");
    };
    let listed = conflicts(&config).unwrap();
    for conflict in &listed {
        eprintln!("{conflict}");
    }
    assert_eq!(listed.len(), 1);
    let conflict = &listed[0];
    assert_eq!((conflict.number, conflict.writer), stopped_record(stop));
    assert_eq!(conflict.kind, ConflictKind::ObservationsDiffer);
    assert!(possible_kinds(&stop).contains(&conflict.kind));
    assert_eq!(conflict.readings.len(), 3);
    assert!(conflict.readings.iter().all(|reading| reading.sound));
    assert_eq!(conflict.recommended, Choice::KeepReading(place(3)));

    let wrong = preview(&config, &conflict.id, &Choice::KeepReading(place(1))).unwrap();
    eprintln!("{wrong}");
    assert_eq!(wrong.chain_follows, Some(false));
    let shown = preview(&config, &conflict.id, &conflict.recommended).unwrap();
    eprintln!("{shown}");
    assert_eq!(shown.chain_follows, Some(true));
    assert_eq!(shown.set_aside.len(), 2);
    assert_eq!(shown.written.len(), 2);
    assert!(
        matches!(open(&config, &clock), Err(EngineError::Stopped(_))),
        "preview wrote nothing"
    );

    let unknown = resolve(&config, "c000000000000", &shown.choice, decider("x"));
    assert!(matches!(
        unknown,
        Err(EngineError::Resolve(ResolveError::NoSuchConflict { .. }))
    ));
    let unfit = resolve(&config, &conflict.id, &Choice::KeepBoth, decider("x"));
    let Err(EngineError::Resolve(ResolveError::ChoiceNotAllowed { allowed, .. })) = unfit else {
        panic!("{unfit:?}");
    };
    assert_eq!(allowed, ConflictKind::ObservationsDiffer.choices());

    let note = "place 3's reading is the one the next record follows";
    let done = resolve(&config, &conflict.id, &conflict.recommended, decider(note)).unwrap();
    assert!(!done.already);
    let again = resolve(&config, &conflict.id, &conflict.recommended, decider(note)).unwrap();
    assert!(again.already, "resolving twice is idempotent");
    assert_eq!(again.decision, done.decision);
    let other = resolve(
        &config,
        &conflict.id,
        &Choice::KeepReading(place(1)),
        decider(note),
    );
    assert!(matches!(
        other,
        Err(EngineError::Resolve(ResolveError::AlreadyResolved { .. }))
    ));

    let engine = open(&config, &clock).unwrap();
    assert_eq!(
        engine.index().bytes(),
        before,
        "the same index as before the edits"
    );
    assert_eq!(
        engine.report().failures,
        0,
        "{:?}",
        engine.report().recent_failures
    );
    all_kept(&engine);
    rebuilds(engine, &config);
    assert!(conflicts(&config).unwrap().is_empty());
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-008
#[test]
fn keeping_both_gives_the_other_readings_corrections_again() {
    let work = fresh_folder("both");
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    filled(&work, &config, &clock, 20);
    let objects: Vec<_> = {
        let engine = open(&config, &clock).unwrap();
        let objects = engine.index().objects().collect();
        engine.close().unwrap();
        objects
    };
    let target = records(&config.places[0].root)[1].clone();
    forge(&at_place(&config, 1, &target), |record| {
        record.at = TimeMs(record.at.0 + 1);
        record.facts.push(Fact::Withdrawn { object: objects[0] });
    });
    forge(&at_place(&config, 2, &target), |record| {
        record.at = TimeMs(record.at.0 + 2);
        record.facts.push(Fact::Held { object: objects[1] });
    });
    let listed = conflicts(&config).unwrap();
    assert_eq!(listed.len(), 1);
    eprintln!("{}", listed[0]);
    assert_eq!(listed[0].kind, ConflictKind::CorrectionsDiffer);
    assert_eq!(listed[0].recommended, Choice::KeepBoth);
    let shown = preview(&config, &listed[0].id, &Choice::KeepBoth).unwrap();
    eprintln!("{shown}");
    assert_eq!(shown.replayed.len(), 2);
    resolve(
        &config,
        &listed[0].id,
        &Choice::KeepBoth,
        decider("both corrections stand"),
    )
    .unwrap();
    let engine = open(&config, &clock).unwrap();
    assert!(engine.record(objects[0]).unwrap().unwrap().withdrawn);
    assert!(engine.record(objects[1]).unwrap().unwrap().held);
    rebuilds(engine, &config);
    // Opened again, the corrections are not given a second time.
    let engine = open(&config, &clock).unwrap();
    assert_eq!(engine.report().committed, 0);
    engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-008
#[test]
fn deferring_keeps_the_rest_working_until_decided() {
    let work = fresh_folder("defer");
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    filled(&work, &config, &clock, 20);
    let target = records(&config.places[0].root)[1].clone();
    forge(&at_place(&config, 1, &target), |record| {
        record.at = TimeMs(record.at.0 + 1)
    });
    assert!(matches!(
        open(&config, &clock),
        Err(EngineError::Stopped(_))
    ));
    let conflict = conflicts(&config).unwrap().remove(0);
    let deferred = resolve(
        &config,
        &conflict.id,
        &Choice::Defer,
        decider("look at it next week"),
    )
    .unwrap();
    let new_writer = deferred.decision.new_writer.unwrap();
    assert!(deferred.preview.left_out >= 1);

    let mut engine = open(&config, &clock).unwrap();
    assert_eq!(
        engine.archive().writer(),
        new_writer,
        "the rest goes on under a new writer"
    );
    let (more, summary) = tree(&work, "more", plain(29, 8));
    engine
        .adopt_tree(&more, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert_eq!(engine.report().accepted, summary.files);
    rebuilds(engine, &config);
    let still = conflicts(&config).unwrap();
    assert_eq!(still.len(), 1);
    assert_eq!(
        still[0].decision.as_ref().unwrap().choice,
        ChoiceKind::Defer
    );
    let again = resolve(
        &config,
        &conflict.id,
        &Choice::Defer,
        decider("look at it next week"),
    )
    .unwrap();
    assert!(again.already);

    resolve(
        &config,
        &conflict.id,
        &still[0].recommended,
        decider("decided"),
    )
    .unwrap();
    let mut engine = open(&config, &clock).unwrap();
    adopt_again(&mut engine, &work);
    clock.advance(2 * 3_600_000);
    engine.run_until_idle().unwrap();
    assert_eq!(engine.index().len() as u64, 20 + summary.files);
    all_kept(&engine);
    rebuilds(engine, &config);
    assert!(conflicts(&config).unwrap().is_empty());
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-008
#[test]
fn a_gap_is_resolved_from_an_old_disk_or_by_a_new_writer() {
    let work = fresh_folder("gap");
    let config = three_places(&work);
    let clock = ManualHostClock::new(START_MS);
    let before = filled(&work, &config, &clock, 40);
    let old_disk = work.join("old-disk");
    copy_tree(&config.places[0].root, &old_disk);
    let files = records(&config.places[0].root);
    let middle = files[files.len() / 2].clone();
    for n in 1..=3 {
        fs::remove_file(at_place(&config, n, &middle)).unwrap();
    }
    let Err(EngineError::Stopped(stop)) = open(&config, &clock) else {
        panic!("no stop");
    };
    let listed = conflicts(&config).unwrap();
    assert_eq!(listed.len(), 1);
    eprintln!("{}", listed[0]);
    assert_eq!(listed[0].kind, ConflictKind::Gap);
    assert!(possible_kinds(&stop).contains(&listed[0].kind));
    assert_eq!(listed[0].recommended, Choice::ResumeAsNewWriter);
    let restore = Choice::RestoreFromPlace(old_disk.clone());
    let shown = preview(&config, &listed[0].id, &restore).unwrap();
    assert_eq!(shown.written.len(), 3);
    resolve(
        &config,
        &listed[0].id,
        &restore,
        decider("the old disk still had it"),
    )
    .unwrap();
    let engine = open(&config, &clock).unwrap();
    assert_eq!(engine.index().bytes(), before);
    rebuilds(engine, &config);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-009
#[test]
fn every_kind_has_a_way_forward_and_every_stop_has_kinds() {
    for kind in ConflictKind::ALL {
        assert!(!kind.choices().is_empty(), "{kind:?}");
        assert_eq!(kind.choices()[0], kind.recommended(), "{kind:?}");
        assert!(!kind.words().is_empty());
    }
    let stops = [
        Stop::Conflict {
            number: RecordNo(2),
            writer: writer(),
        },
        Stop::Gap {
            writer: writer(),
            missing: RecordNo(2),
        },
    ];
    let mut covered: Vec<ConflictKind> = Vec::new();
    for stop in stops {
        assert!(!possible_kinds(&stop).is_empty());
        for kind in possible_kinds(&stop) {
            assert!(kind.blocks_opening(), "{kind:?}");
            covered.push(*kind);
        }
    }
    for kind in ConflictKind::ALL {
        assert_eq!(covered.contains(&kind), kind.blocks_opening(), "{kind:?}");
    }
}

// covers: REQ-ENGINE-010
#[test]
fn the_same_journals_give_the_same_conflicts_ids_and_bytes() {
    type Run = (Vec<Conflict>, Vec<(PathBuf, Vec<u8>)>);
    let mut runs: Vec<Run> = Vec::new();
    let mut works = Vec::new();
    for _ in 0..2 {
        let work = fresh_folder("same");
        let config = three_places(&work);
        let clock = ManualHostClock::new(START_MS);
        filled(&work, &config, &clock, 16);
        let target = records(&config.places[0].root)[1].clone();
        forge(&at_place(&config, 1, &target), |record| {
            record.at = TimeMs(record.at.0 + 1)
        });
        forge(&at_place(&config, 2, &target), |record| {
            record.at = TimeMs(record.at.0 + 2)
        });
        let listed = conflicts(&config).unwrap();
        resolve(
            &config,
            &listed[0].id,
            &listed[0].recommended,
            decider("same"),
        )
        .unwrap();
        let mut files = Vec::new();
        for spec in &config.places {
            for (path, _, _) in fingerprint(&spec.root) {
                let full = spec.root.join(&path);
                let journal = path.starts_with("journal")
                    || path.starts_with("journal-aside")
                    || path.starts_with("journal-decisions");
                if journal && full.is_file() {
                    files.push((path, fs::read(full).unwrap()));
                }
            }
        }
        runs.push((listed, files));
        works.push(work);
    }
    assert_eq!(
        runs[0].0, runs[1].0,
        "the same conflicts, in the same order, with the same ids"
    );
    assert_eq!(
        runs[0].1, runs[1].1,
        "the same journal bytes after the same resolution"
    );
    for work in works {
        fs::remove_dir_all(work).unwrap();
    }
}

/// A small seeded generator for the damage.
struct Dice(u64);

impl Dice {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }
}

/// One random damage or edit of a record file, at one place or at all.
fn damage(config: &EngineConfig, dice: &mut Dice, objects: &[smriti_core::ObjectId]) -> String {
    let files = records(&config.places[0].root);
    let file = files[1 + dice.below(files.len() as u64 - 1) as usize].clone();
    let one = 1 + dice.below(3) as usize;
    let path = at_place(config, one, &file);
    if !path.exists() {
        return "nothing".to_owned();
    }
    let object = objects[dice.below(objects.len() as u64) as usize];
    match dice.below(7) {
        0 => {
            let mut bytes = fs::read(&path).unwrap();
            let at = dice.below(bytes.len() as u64) as usize;
            bytes[at] ^= 0x5a;
            fs::write(&path, bytes).unwrap();
            format!("flipped a byte of {file:?} at place {one}")
        }
        1 => {
            forge(&path, |record| record.at = TimeMs(record.at.0 + 7));
            format!("resealed {file:?} with another moment at place {one}")
        }
        2 => {
            forge(&path, |record| {
                record.facts.push(Fact::Withdrawn { object })
            });
            format!("resealed {file:?} with a withdrawal at place {one}")
        }
        3 => {
            forge(&path, |record| {
                record.facts.push(Fact::Removed {
                    object,
                    place: place(1),
                })
            });
            format!("resealed {file:?} with a removal at place {one}")
        }
        4 => {
            for n in 1..=3 {
                let _gone = fs::remove_file(at_place(config, n, &file));
            }
            format!("removed {file:?} at every place")
        }
        5 => {
            for n in 1..=3 {
                if let Ok(mut bytes) = fs::read(at_place(config, n, &file)) {
                    let half = bytes.len() / 2;
                    bytes.truncate(half);
                    fs::write(at_place(config, n, &file), bytes).unwrap();
                }
            }
            format!("cut {file:?} short at every place")
        }
        _ => {
            for n in 1..=3 {
                let path = at_place(config, n, &file);
                if path.exists() {
                    forge(&path, |record| record.previous = None);
                }
            }
            format!("resealed {file:?} without its previous record at every place")
        }
    }
}

// covers: REQ-ENGINE-009
#[test]
fn random_damage_ends_in_a_clean_merge_after_the_recommended_choices() {
    let seeds: u64 = std::env::var("SMRITI_DAMAGE_SEEDS").map_or(6, |text| text.parse().unwrap());
    for seed in 1..=seeds {
        let work = fresh_folder("damage");
        let config = three_places(&work);
        let clock = ManualHostClock::new(START_MS);
        filled(&work, &config, &clock, 24);
        let objects: Vec<_> = {
            let engine = open(&config, &clock).unwrap();
            let objects = engine.index().objects().collect();
            engine.close().unwrap();
            objects
        };
        let mut dice = Dice(seed);
        for _ in 0..=dice.below(3) {
            let done = damage(&config, &mut dice, &objects);
            eprintln!("seed {seed}: {done}");
        }
        let mut kinds = Vec::new();
        for _round in 0..12 {
            let listed = conflicts(&config).unwrap();
            match open(&config, &clock) {
                Ok(engine) => {
                    assert!(
                        listed
                            .iter()
                            .all(|conflict| !conflict.kind.blocks_opening()),
                        "seed {seed}"
                    );
                    engine.close().unwrap();
                }
                Err(EngineError::Stopped(stop)) => {
                    let first = listed
                        .iter()
                        .find(|conflict| conflict.kind.blocks_opening());
                    let first = first.unwrap_or_else(|| panic!("seed {seed}: {stop:?} not listed"));
                    assert_eq!(
                        (first.number, first.writer),
                        stopped_record(stop),
                        "seed {seed}"
                    );
                    assert!(possible_kinds(&stop).contains(&first.kind), "seed {seed}");
                }
                Err(error) => panic!("seed {seed}: {error}"),
            }
            // Opening may have repaired a damaged tail by writing the lost facts again (no
            // sound reading of it exists anywhere): list again before a person chooses.
            let listed = conflicts(&config).unwrap();
            let Some(next) = listed.first() else {
                break;
            };
            kinds.push(next.kind);
            eprintln!("seed {seed}: resolving {next}");
            resolve(&config, &next.id, &next.recommended, decider("recommended")).unwrap();
        }
        assert!(
            conflicts(&config).unwrap().is_empty(),
            "seed {seed}: conflicts left"
        );
        let mut engine = open(&config, &clock).unwrap();
        adopt_again(&mut engine, &work);
        clock.advance(2 * 3_600_000);
        engine.run_until_idle().unwrap();
        assert_eq!(engine.index().len(), objects.len(), "seed {seed}");
        all_kept(&engine);
        rebuilds(engine, &config);
        eprintln!("seed {seed}: resolved {kinds:?}");
        fs::remove_dir_all(&work).unwrap();
    }
}

/// Copies a folder tree, with a list instead of recursion.
fn copy_tree(from: &Path, to: &Path) {
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, target)) = folders.pop() {
        fs::create_dir_all(&target).unwrap();
        for entry in fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            let into = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                folders.push((entry.path(), into));
            } else {
                fs::copy(entry.path(), into).unwrap();
            }
        }
    }
}
