//! The engine's status on real folder places: media and offline marks declared from the place
//! specs, a group of disks declared as one device, and the 3-2-1 picture of every object and
//! of the archive, which the index rebuilt from the files gives back.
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
    missing_docs,
    unused_results
)]

mod support;

use std::fs;

use smriti_core::{Answer, Arrangement, DeviceGroup, DomainId, MediaKind};
use smriti_engine::{Engine, SystemHostClock, rebuild_index};
use smriti_layout::generator::{InventedChecker, invented_config};
use support::*;

// covers: REQ-PLACEATTR-001
#[test]
fn the_engine_declares_media_and_groups_and_gives_the_three_two_one_picture() {
    let work = fresh_folder("status");
    let (root, _) = tree(&work, "tree", plain(23, 12));
    let mut config = three_places(&work);
    let media = [
        (MediaKind::SolidState, false),
        (MediaKind::SpinningDisk, false),
        (MediaKind::Tape, true),
    ];
    for (spec, (kind, offline)) in config.places.iter_mut().zip(media) {
        *spec = spec.clone().with_media(kind, offline);
    }
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let objects: Vec<_> = engine.index().objects().collect();
    assert_eq!(objects.len(), 12);
    let totals = engine.three_two_one().unwrap();
    eprintln!("{totals:?}");
    assert_eq!(totals.objects, 12);
    assert_eq!(
        totals.all_three, 12,
        "three devices, three kinds, one offline"
    );
    assert_eq!(totals.all_three_bytes, totals.bytes);
    let one = engine.spread(objects[0]).unwrap().unwrap();
    assert_eq!(
        (one.copies, one.media_kinds, one.offline, one.sites),
        (3, 3, 1, 2)
    );

    // Places 1 and 2 turn out to be two disks of one mirrored box: one device.
    let group = DeviceGroup {
        device: DomainId(201),
        arrangement: Arrangement::Mirrored,
        disks: vec![DomainId(202)],
    };
    assert_eq!(engine.group_devices(group.clone()).unwrap(), Answer::Taken);
    let totals = engine.three_two_one().unwrap();
    assert_eq!((totals.three_copies, totals.all_three), (0, 0));
    assert_eq!(totals.two_media, 12);
    let one = engine.spread(objects[0]).unwrap().unwrap();
    assert_eq!((one.copies, one.media_kinds), (2, 2));

    // The files are enough: the rebuilt index has the same media, groups and picture.
    let live = engine.index().bytes();
    engine.close().unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), live);
    assert!(rebuilt.places().attributes(place(3)).offline);
    assert!(rebuilt.places().membership(DomainId(202)).is_some());

    // A spec that changes a medium declares it again at the next opening: both disks of the
    // box are tape now, like place 3, so the copies are on one kind.
    for spec in config.places.iter_mut().take(2) {
        *spec = spec.clone().with_media(MediaKind::Tape, false);
    }
    let engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    assert_eq!(
        engine.index().places().attributes(place(1)).media,
        MediaKind::Tape
    );
    let one = engine.spread(objects[0]).unwrap().unwrap();
    assert_eq!((one.copies, one.media_kinds), (2, 1));
    engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}
