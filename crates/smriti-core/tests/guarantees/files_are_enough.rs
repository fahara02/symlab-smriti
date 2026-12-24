//! Guarantee 6, The files are enough: the index is a cache. Folded from committed facts, it
//! equals byte for byte the index rebuilt from the journals in the places' files alone; every
//! value has one canonical encoding and the strict decoder takes back only that. This file runs
//! calm and faulty worlds and compares them with their files, and attacks the decoder.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    missing_docs,
    unused_results
)]
#![allow(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::print_stdout
)]
#![allow(clippy::wildcard_enum_match_arm, clippy::let_underscore_must_use)]
#![allow(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

#[path = "../support/mod.rs"]
mod support;

use smriti_core::*;
use support::setup::*;
use support::world::{Config, World};

// covers: REQ-FILES-001
#[test]
fn a_calm_year_and_faulty_years_rebuild_from_the_files_byte_for_byte() {
    let mut world = World::new(Config::calm(1, five_places(), 8));
    world.start();
    for n in 1..=8 {
        world.offer(n);
    }
    for _ in 0..12 {
        world.run_until(world.now + 30 * DAY_MS);
        world.check_rebuild();
    }
    assert!(!world.index.objects.is_empty());
    for seed in 1_000..1_008 {
        let outcome = World::new(Config::random(seed)).run();
        assert!(outcome.checks_of_rebuild > 0);
    }
}

// covers: REQ-FILES-002
#[test]
fn records_object_records_and_tables_read_back_as_written_and_nothing_else() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    for n in 1..=3 {
        bench.step(Command::Accept(incoming(n)));
    }
    bench.settle(500);
    for record in bench.index.objects.values() {
        let mut out = Encoder::new();
        record.encode(&mut out);
        assert_eq!(
            decode_whole::<ObjectRecord>(out.bytes()).as_ref(),
            Ok(record)
        );
        let mut longer = out.bytes().to_vec();
        longer.push(0);
        assert!(
            decode_whole::<ObjectRecord>(&longer).is_err(),
            "trailing bytes refused"
        );
        if record.copies.len() >= 2 {
            let mut swapped = record.clone();
            swapped.copies.swap(0, 1);
            let mut out = Encoder::new();
            swapped.encode(&mut out);
            assert!(
                matches!(
                    decode_whole::<ObjectRecord>(out.bytes()),
                    Err(DecodeError::NotCanonical { .. })
                ),
                "copies out of order refused"
            );
        }
    }
    let mut out = Encoder::new();
    bench.index.places.encode(&mut out);
    assert_eq!(
        decode_whole::<PlaceTable>(out.bytes()).as_ref(),
        Ok(&bench.index.places)
    );
    let record = JournalRecord {
        number: RecordNo(3),
        writer: writer(1),
        previous: None,
        at: TimeMs(9),
        facts: vec![Fact::Held { object: object(1) }],
    };
    let sealed = SealedRecord::seal(record, &StandHash);
    let bytes = sealed.to_bytes();
    assert_eq!(
        SealedRecord::from_bytes(&bytes, &StandHash).as_ref(),
        Ok(&sealed)
    );
    let mut edited = bytes.clone();
    edited[5] ^= 1;
    assert!(SealedRecord::from_bytes(&edited, &StandHash).is_err());
}

// Deliberate break: in crates/smriti-core/src/journal/chain.rs, keep check outcomes only in the
// index: in `seal_next`, the record's "facts: facts.clone()," becomes
// "facts: facts.iter().filter(|fact| !matches!(fact, Fact::Checked { .. })).cloned().collect(),"
// while the commit still gives out every fact.
// Result recorded in docs/deliberate-breaks.md.
