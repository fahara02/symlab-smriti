//! Media kinds, offline marks and labels: declared and journaled facts, read back from old
//! journals as unknown, counted in the 3-2-1 picture as guarantee 4 counts, and labels kept
//! within their limits.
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

mod support;

use smriti_core::*;
use support::setup::*;
use support::world::{Config, World};

fn table(spots: &[Spot], extra: &[Fact]) -> PlaceTable {
    let mut table = PlaceTable::default();
    for command in declarations(spots) {
        match command {
            Command::DeclareDomain(node) => table.apply(&Fact::DomainDeclared(node)),
            Command::DeclarePlace(declared) => table.apply(&Fact::PlaceDeclared(declared)),
            _ => {}
        }
    }
    for fact in extra {
        table.apply(fact);
    }
    table
}

fn described(n: u8, media: MediaKind, offline: bool) -> Fact {
    Fact::PlaceDescribed(PlaceAttributes {
        place: place(n),
        media,
        offline,
    })
}

fn verified_at(places: &[u8], at: u64) -> ObjectRecord {
    let mut record = ObjectRecord::new(object(1), ByteCount(1), None);
    for n in places {
        record.apply(&Fact::Stored {
            object: object(1),
            place: place(*n),
            at: TimeMs(at),
        });
    }
    record
}

fn label(key: &str, value: &str) -> Label {
    Label {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

// covers: REQ-ATTR-001
#[test]
fn a_place_declares_its_medium_and_offline_mark_and_a_later_one_replaces_it() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    let describe = |n: u8, media, offline| {
        Command::DescribePlace(PlaceAttributes {
            place: place(n),
            media,
            offline,
        })
    };
    assert_eq!(
        bench.archive.places().attributes(place(1)),
        PlaceAttributes::unknown(place(1))
    );
    let step = bench.step(describe(1, MediaKind::Tape, true));
    assert_eq!(step.answer, Answer::Taken);
    assert_eq!(
        bench.step(describe(1, MediaKind::Tape, true)).answer,
        Answer::AlreadyHad
    );
    assert_eq!(
        bench.step(describe(9, MediaKind::Tape, false)).answer,
        Answer::Refused(Refused::UnknownPlace)
    );
    bench.step(describe(1, MediaKind::SolidState, false));
    bench.settle(200);
    let now = bench.archive.places().attributes(place(1));
    assert_eq!((now.media, now.offline), (MediaKind::SolidState, false));
    assert_eq!(bench.index.places.attributes(place(1)), now);
    assert_eq!(bench.index.places, *bench.archive.places());
    for kind in MediaKind::ALL {
        let mut out = Encoder::new();
        kind.encode(&mut out);
        assert_eq!(decode_whole::<MediaKind>(out.bytes()), Ok(kind));
    }
}

// covers: REQ-ATTR-002
#[test]
fn old_journals_read_back_with_unknown_media_and_no_place_offline() {
    // The facts of earlier versions keep their encoding, byte for byte.
    let spot = four_places()[0];
    let declared = place_declaration(&spot);
    let mut old = Encoder::new();
    old.tag(1);
    declared.place.encode(&mut old);
    declared.volume.encode(&mut old);
    old.bool(declared.can_hold);
    old.bool(declared.offline_only);
    declared.check_age_max.encode(&mut old);
    declared.failure_ppb_year.encode(&mut old);
    declared.damage_ppb_year.encode(&mut old);
    let mut now = Encoder::new();
    Fact::PlaceDeclared(declared).encode(&mut now);
    assert_eq!(old.bytes(), now.bytes());
    // A journal written without the new facts rebuilds with every medium unknown.
    let mut world = World::new(Config::calm(3, four_places(), 4));
    world.start();
    for n in 1..=4 {
        world.offer(n);
    }
    world.run_until(10 * DAY_MS);
    let rebuilt = world.rebuilt_index();
    for spot in four_places() {
        assert_eq!(
            rebuilt.places.attributes(spot.place),
            PlaceAttributes::unknown(spot.place)
        );
    }
    for record in rebuilt.objects.values() {
        let picture = spread(
            record,
            &rebuilt.places,
            DomainLevel::Device,
            world.host_now(),
        );
        assert_eq!((picture.media_kinds, picture.offline), (0, 0));
        assert!(!picture.rule().media);
    }
    world.final_checks();
}

// covers: REQ-ATTR-003
#[test]
fn the_three_two_one_picture_counts_fresh_copies_by_distinct_nodes() {
    let table = table(
        &four_places(),
        &[
            described(1, MediaKind::SolidState, false),
            described(2, MediaKind::Tape, true),
            described(3, MediaKind::SpinningDisk, false),
            described(4, MediaKind::Unknown, true),
        ],
    );
    let now = TimeMs(20);
    // Two folders on one disk: one node, one kind (the lowest declared), offline once.
    let one_disk = spread(&verified_at(&[1, 2], 10), &table, DomainLevel::Device, now);
    assert_eq!(
        one_disk,
        Spread {
            copies: 1,
            media_kinds: 1,
            offline: 1,
            sites: 1
        }
    );
    assert_eq!(
        one_disk.rule(),
        ThreeTwoOne {
            copies: false,
            media: false,
            away: true
        }
    );
    // Three devices at two sites, two declared kinds; the unknown medium is no kind.
    let all = spread(
        &verified_at(&[1, 3, 4], 10),
        &table,
        DomainLevel::Device,
        now,
    );
    assert_eq!((all.copies, all.media_kinds, all.sites), (3, 2, 2));
    assert!(all.rule().all());
    // A check older than its place's age counts for nothing.
    let stale = spread(
        &verified_at(&[1, 3, 4], 0),
        &table,
        DomainLevel::Device,
        TimeMs(31 * DAY_MS),
    );
    assert_eq!(stale, Spread::default());
    assert!(!stale.rule().copies && !stale.rule().media && !stale.rule().away);
    // A striped set counts as one device: its kinds count once.
    let grouped = table_with_group();
    let picture = spread(
        &verified_at(&[1, 3, 4], 10),
        &grouped,
        DomainLevel::Device,
        now,
    );
    assert_eq!((picture.copies, picture.media_kinds), (2, 1));
    assert!(picture.media_kinds <= picture.copies);
}

fn table_with_group() -> PlaceTable {
    table(
        &four_places(),
        &[
            described(1, MediaKind::SolidState, false),
            described(3, MediaKind::SpinningDisk, false),
            Fact::DevicesGrouped(DeviceGroup {
                device: device_id(0),
                arrangement: Arrangement::Parity,
                disks: vec![device_id(1)],
            }),
        ],
    )
}

// covers: REQ-LABEL-001
#[test]
fn labels_outside_their_limits_are_refused_with_a_typed_problem() {
    let ok = |set: &[Label], unset: &[&str]| {
        let unset: Vec<String> = unset.iter().map(|key| (*key).to_owned()).collect();
        check_change(set, &unset)
    };
    assert_eq!(ok(&[label("collection", "north")], &[]), Ok(()));
    assert_eq!(ok(&[], &[]), Err(LabelProblem::Empty));
    assert_eq!(ok(&[label("", "x")], &[]), Err(LabelProblem::KeyLength));
    assert_eq!(
        ok(&[label(&"k".repeat(65), "x")], &[]),
        Err(LabelProblem::KeyLength)
    );
    assert_eq!(
        ok(&[label("Key", "x")], &[]),
        Err(LabelProblem::KeyCharacters)
    );
    assert_eq!(
        ok(&[label("-key", "x")], &[]),
        Err(LabelProblem::KeyCharacters)
    );
    assert_eq!(ok(&[label("k", "")], &[]), Err(LabelProblem::ValueLength));
    assert_eq!(
        ok(&[label("k", &"v".repeat(257))], &[]),
        Err(LabelProblem::ValueLength)
    );
    assert_eq!(
        ok(&[label("k", "a\nb")], &[]),
        Err(LabelProblem::ValueCharacters)
    );
    assert_eq!(
        ok(&[label("b", "1"), label("a", "1")], &[]),
        Err(LabelProblem::KeyOrder)
    );
    assert_eq!(ok(&[label("a", "1")], &["a"]), Err(LabelProblem::KeyOrder));
    let many: Vec<Label> = (0..33).map(|n| label(&format!("k{n:02}"), "v")).collect();
    assert_eq!(ok(&many, &[]), Err(LabelProblem::TooMany));
    let mut bench = Bench::new(&small_settings(1), &four_places());
    let change = LabelChange {
        object: object(1),
        set: vec![label("Bad", "x")],
        unset: Vec::new(),
    };
    assert_eq!(
        bench.step(Command::Label(change)).answer,
        Answer::Refused(Refused::Label(LabelProblem::KeyCharacters))
    );
    // Random bytes read as a change give typed errors, never a panic.
    let mut rng = support::rng::Rng::new(5);
    for _ in 0..2_000 {
        let length = rng.below(64) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| rng.below(256) as u8).collect();
        let _ = decode_whole::<LabelChange>(&bytes);
        let _ = decode_whole::<DeviceGroup>(&bytes);
        let _ = decode_whole::<PlaceAttributes>(&bytes);
    }
}

// covers: REQ-LABEL-002
#[test]
fn label_changes_are_journaled_and_folded_in_order_within_the_bound() {
    let mut bench = Bench::new(&small_settings(1), &four_places());
    bench.step(Command::Accept(incoming(1)));
    bench.settle(500);
    let change = |set: Vec<Label>, unset: Vec<&str>| {
        Command::Label(LabelChange {
            object: object(1),
            set,
            unset: unset.into_iter().map(str::to_owned).collect(),
        })
    };
    let first = change(
        vec![label("collection", "north"), label("year", "2024")],
        vec![],
    );
    assert_eq!(bench.step(first).answer, Answer::Taken);
    let second = change(vec![label("collection", "south")], vec!["year"]);
    assert_eq!(bench.step(second).answer, Answer::Taken);
    bench.settle(500);
    assert_eq!(
        bench.index.labels[&object(1)],
        vec![label("collection", "south")]
    );
    // Every change is in the journal, in order: the history is kept.
    let journaled: Vec<LabelChange> = bench
        .events
        .iter()
        .filter_map(|event| match event {
            EventKind::Committed { facts, .. } => Some(facts.clone()),
            _ => None,
        })
        .flatten()
        .filter_map(|fact| match fact {
            Fact::Labelled(change) => Some(change),
            _ => None,
        })
        .collect();
    assert_eq!(journaled.len(), 2);
    assert_eq!(journaled[0].set[1], label("year", "2024"));
    // The fold skips a change that would pass the bound, and keeps the labels it had.
    let full: Vec<Label> = (0..32).map(|n| label(&format!("k{n:02}"), "v")).collect();
    let over = LabelChange {
        object: object(1),
        set: vec![label("zz", "v")],
        unset: Vec::new(),
    };
    assert_eq!(changed_labels(&full, &over), Err(LabelProblem::TooMany));
    let replace = LabelChange {
        object: object(1),
        set: vec![label("k00", "w")],
        unset: vec!["k01".to_owned()],
    };
    let next = changed_labels(&full, &replace).unwrap();
    assert_eq!(next.len(), 31);
    assert_eq!(label_value(&next, "k00"), Some("w"));
    assert_eq!(label_value(&next, "k01"), None);
}
