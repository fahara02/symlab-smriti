//! A sealed place (encryption at rest): its copies are sealed on the disk, verified and read
//! back through the seal, and the plain bytes never lie on that disk.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;

use smriti_core::CopyState;
use smriti_engine::{Engine, SystemHostClock};
use smriti_layout::generator::{InventedChecker, TreeSpec, invented_config};
use support::*;

// covers: REQ-ENGINE-013
#[test]
fn a_sealed_place_keeps_only_sealed_bytes_and_its_copies_verify_and_read_back_plain() {
    let work = fresh_folder("sealed");
    let key = work.join("place-1.key");
    smriti_store::write_new_key_file(&key).unwrap();
    let spec = TreeSpec {
        seed: 11,
        files: 12,
        sources: 1,
        group_files_max: 6,
        anomalies: false,
    };
    let (root, _summary) = tree(&work, "tree", spec);
    let mut config = three_places(&work);
    config.places[0] = config.places[0].clone().with_seal_key(key);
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
