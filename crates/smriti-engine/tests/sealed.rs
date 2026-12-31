//! A sealed place (encryption at rest): its copies are sealed on the disk, verified and read
//! back through the seal, and the plain bytes never lie on that disk.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use smriti_core::{CopyState, fnv1a};
use smriti_engine::{
    Engine, EngineConfig, EngineError, EscrowRequest, KEY_LEDGER_FILE, KeyEvent, SystemHostClock,
    TenantName, append_key_event, escrow_tenant_key, new_tenant_key, read_key_ledger, shred_key,
};
use smriti_layout::generator::{InventedChecker, TreeSpec, invented_config};
use smriti_store::{EscrowCost, Passphrase, PlaceError, PlaceLocation, SealFault, SealKey};
use support::*;

/// A cheap derivation for the escrow bundles of these tests.
const CHEAP: EscrowCost = EscrowCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};

/// A new key file `<name>.key` in `work`, its escrow bundle `<name>.escrow`, and its id.
fn key_and_escrow(work: &Path, name: &str) -> (PathBuf, PathBuf, [u8; 8]) {
    let key = work.join(format!("{name}.key"));
    smriti_store::write_new_key_file(&key).unwrap();
    let loaded = SealKey::load(&key, PlaceLocation::Remote).unwrap();
    let bundle = work.join(format!("{name}.escrow"));
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    smriti_store::write_escrow_with(&loaded, &passphrase, &bundle, CHEAP).unwrap();
    (key, bundle, loaded.id())
}

/// The archive's own key made in `work/home` and escrowed in `work/archive.escrow`.
fn archive_key(work: &Path) -> [u8; 8] {
    let home = work.join("home");
    let kek = new_tenant_key(&home, &TenantName::archive(), 1).unwrap();
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    let bundle = work.join("archive.escrow");
    let request = EscrowRequest {
        passphrase: &passphrase,
        bundle: &bundle,
        cost: CHEAP,
    };
    escrow_tenant_key(&home, &TenantName::archive(), &request, 2).unwrap();
    kek
}

/// Opens the engine and closes it again.
fn open_and_close(config: &EngineConfig) {
    let engine = Engine::open(config, Box::new(SystemHostClock::new())).unwrap();
    let _index = engine.close().unwrap();
}

/// The sealing fault that refused the opening at `place(n)`.
fn refusal(config: &EngineConfig, n: u8) -> SealFault {
    match Engine::open(config, Box::new(SystemHostClock::new())) {
        Err(EngineError::Place {
            place: refused,
            error: PlaceError::Sealing(fault),
        }) => {
            assert_eq!(refused, place(n));
            fault
        }
        Err(other) => panic!("refused otherwise: {other}"),
        Ok(_engine) => panic!("opened"),
    }
}

// covers: REQ-ENGINE-013
#[test]
fn a_sealed_place_keeps_only_sealed_bytes_and_its_copies_verify_and_read_back_plain() {
    let work = fresh_folder("sealed");
    let _kek = archive_key(&work);
    let (key, bundle, _id) = key_and_escrow(&work, "place-1");
    let spec = TreeSpec {
        seed: 11,
        files: 12,
        sources: 1,
        group_files_max: 6,
        anomalies: false,
    };
    let (root, _summary) = tree(&work, "tree", spec);
    let mut config = three_places(&work);
    config.places[0] = config.places[0]
        .clone()
        .with_seal_key(key)
        .with_seal_escrow(bundle);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    assert!(adopted.offered > 0);
    for object in engine.index().objects().collect::<Vec<_>>() {
        let record = engine.record(object).unwrap().unwrap();
        for n in 1..=3 {
            assert!(
                matches!(record.copy_at(place(n)), Some(CopyState::Verified { .. })),
                "{object:?} verified at {n}"
            );
        }
        // Through the seal: the plain bytes, hashing to the object.
        assert_eq!(
            copy_hash(engine.copies(place(1)).unwrap(), object),
            Some(object)
        );
        // On the disk of the sealed place: other bytes, not the plain ones.
        let sealed = fs::read(content_path(&work.join("place-1"), object)).unwrap();
        let plain = fs::read(content_path(&work.join("place-2"), object)).unwrap();
        assert_ne!(sealed, plain, "the sealed place holds no plain copy");
        if plain.len() >= 16 {
            let window = &plain[..16];
            assert!(
                !sealed.windows(16).any(|seen| seen == window),
                "no plain run on the disk"
            );
        }
    }
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-014
#[test]
fn a_sealed_place_without_its_escrow_or_with_another_keys_is_refused_at_opening() {
    let work = fresh_folder("escrow");
    let (key, bundle, _id) = key_and_escrow(&work, "one");
    let (_other, other_bundle, _other_id) = key_and_escrow(&work, "two");
    let mut config = three_places(&work);
    let sealed = config.places[0].clone().with_seal_key(key);
    let cases = [
        (sealed.clone(), SealFault::EscrowMissing),
        (
            sealed.clone().with_seal_escrow(work.join("absent.escrow")),
            SealFault::EscrowMissing,
        ),
        (
            sealed.clone().with_seal_escrow(other_bundle),
            SealFault::EscrowMismatch,
        ),
    ];
    for (spec, expected) in cases {
        config.places[0] = spec;
        assert_eq!(refusal(&config, 1), expected);
    }
    let home = work.join("home");
    assert!(
        !home.join(KEY_LEDGER_FILE).exists(),
        "nothing sealed opened"
    );
    config.places[0] = sealed.with_seal_escrow(bundle);
    let _kek = archive_key(&work);
    open_and_close(&config);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-015
#[test]
fn the_key_ledger_records_each_sealing_once_in_checksummed_lines() {
    let work = fresh_folder("ledger");
    let mut config = three_places(&work);
    let home = work.join("home");
    open_and_close(&config);
    assert!(
        !home.join(KEY_LEDGER_FILE).exists(),
        "no sealed place, no ledger"
    );
    let (key, bundle, id) = key_and_escrow(&work, "one");
    append_key_event(&home, 5, KeyEvent::Created(id)).unwrap();
    let sha256 = smriti_store::sha256_bytes(&fs::read(&bundle).unwrap());
    let escrowed = KeyEvent::Escrowed {
        key: id,
        bundle: sha256,
    };
    append_key_event(&home, 6, escrowed).unwrap();
    let archive = archive_key(&work);
    config.places[0] = config.places[0]
        .clone()
        .with_seal_key(key)
        .with_seal_escrow(bundle);
    open_and_close(&config);
    open_and_close(&config);
    let sealed = KeyEvent::Sealed {
        key: id,
        place: place(1),
    };
    let events: Vec<KeyEvent> = read_key_ledger(&home)
        .unwrap()
        .iter()
        .map(|line| line.event)
        .collect();
    assert_eq!(&events[..2], [KeyEvent::Created(id), escrowed]);
    let created = KeyEvent::TenantKeyCreated {
        tenant: TenantName::archive(),
        kek: archive,
    };
    assert_eq!(events[2], created);
    assert!(matches!(events[3], KeyEvent::Escrowed { key, .. } if key == archive));
    let rest: Vec<KeyEvent> = events[4..]
        .iter()
        .copied()
        .filter(|event| !matches!(event, KeyEvent::PlacesTracked | KeyEvent::ShelfPlace { .. }))
        .collect();
    assert_eq!(rest, [sealed], "the place's own old key is recorded once");
    let text = fs::read_to_string(home.join(KEY_LEDGER_FILE)).unwrap();
    for (seq, line) in (1_u64..).zip(text.lines()) {
        let (body, sum) = line.rsplit_once(" #").unwrap();
        assert_eq!(sum, format!("{:016x}", fnv1a(body.as_bytes())));
        assert!(body.starts_with(&format!("{seq} ")), "{line}");
    }
    torn_and_damaged(&home, &text, events.len() as u64);
    fs::remove_dir_all(&work).unwrap();
}

/// A torn last line is left out and cut before the next append; a changed line is damage.
fn torn_and_damaged(home: &Path, text: &str, lines: u64) {
    let path = home.join(KEY_LEDGER_FILE);
    fs::write(&path, format!("{text}{} 9 retired 0102", lines + 1)).unwrap();
    assert_eq!(read_key_ledger(home).unwrap().len() as u64, lines);
    let line = append_key_event(home, 10, KeyEvent::Retired([7; 8])).unwrap();
    assert_eq!(line.seq, lines + 1);
    let after = fs::read_to_string(&path).unwrap();
    assert_eq!(after.lines().count() as u64, lines + 1);
    assert!(after.starts_with(text) && after.ends_with('\n'));
    let changed = after.replacen(" 6 escrowed", " 7 escrowed", 1);
    fs::write(&path, changed).unwrap();
    assert!(read_key_ledger(home).is_err(), "a changed line is refused");
    assert!(append_key_event(home, 11, KeyEvent::Retired([7; 8])).is_err());
}

// covers: REQ-ENGINE-016
#[test]
fn shredding_destroys_the_key_and_its_escrow_and_is_recorded() {
    let work = fresh_folder("shred");
    let home = work.join("home");
    let (key, bundle, id) = key_and_escrow(&work, "one");
    let (_other, other_bundle, _other_id) = key_and_escrow(&work, "two");
    assert!(shred_key(&home, &key, Some(&other_bundle), 3).is_err());
    assert!(
        key.exists() && other_bundle.exists(),
        "nothing destroyed on a mismatch"
    );
    let _kek = archive_key(&work);
    let mut config = three_places(&work);
    config.places[0] = config.places[0]
        .clone()
        .with_seal_key(key.clone())
        .with_seal_escrow(bundle.clone());
    open_and_close(&config);
    assert_eq!(shred_key(&home, &key, Some(&bundle), 4).unwrap(), id);
    assert!(!key.exists() && !bundle.exists());
    let last = read_key_ledger(&home).unwrap().pop().unwrap();
    assert_eq!(last.event, KeyEvent::Shredded(id));
    assert_eq!(last.at_ms, 4);
    assert_eq!(refusal(&config, 1), SealFault::KeyUnreadable);
    fs::remove_dir_all(&work).unwrap();
}
