//! The lab's stories, each played against the real core: what a visitor can do, and what the
//! archive must do about it. The page's words rest on these.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use smriti_lab::{Belief, World};

const HOUR: u64 = 3_600_000;
const DAY: u64 = 24 * HOUR;
/// The places: two folders on the computer's one disk, the box, the drawer across town.
const PICTURES: usize = 0;
const BACKUP: usize = 1;
const BOX: usize = 2;
const DRAWER: usize = 3;

fn run(world: &mut World, ms: u64) {
    let end = world.now + ms;
    world.run_until(end);
}

/// A world with keepsakes 1 to 3 offered and fully kept.
fn kept_world() -> World {
    let mut world = World::new(7);
    for n in 1..=3 {
        world.offer(n);
    }
    run(&mut world, DAY);
    for n in 1..=3 {
        assert!(world.receipted.contains(&n), "keepsake {n} has its receipt");
        assert_eq!(world.counted(n), 3, "keepsake {n} counted on three disks");
    }
    world
}

#[test]
fn an_offer_gets_a_receipt_then_three_counted_copies() {
    let mut world = World::new(1);
    world.offer(1);
    assert!(!world.receipted.contains(&1), "no receipt before any write");
    run(&mut world, HOUR);
    assert!(world.receipted.contains(&1));
    run(&mut world, DAY);
    assert_eq!(world.counted(1), 3);
    assert!(world.archive.as_ref().unwrap().is_running());
}

#[test]
fn the_risk_number_falls_as_copies_are_made() {
    let mut world = World::new(2);
    world.offer(1);
    run(&mut world, 2_000);
    let early = world.risk(1);
    run(&mut world, DAY);
    assert!(world.risk(1) < early, "{} then {}", early, world.risk(1));
}

#[test]
fn two_folders_on_one_disk_count_once() {
    let world = kept_world();
    for n in 1..=3 {
        let disks = [PICTURES, BACKUP]
            .iter()
            .filter(|place| matches!(world.belief(n, **place), Belief::Verified { .. }))
            .count();
        assert!(
            disks <= 1,
            "keepsake {n}: the archive never spends a copy on the same disk"
        );
    }
}

#[test]
fn a_file_deleted_by_hand_is_noticed_and_put_back() {
    let mut world = kept_world();
    let place = (0..4).find(|p| world.truth(1, *p) == "whole").unwrap();
    world.delete_by_hand(1, place).unwrap();
    assert!(
        matches!(world.belief(1, place), Belief::Verified { .. }),
        "not noticed yet"
    );
    run(&mut world, 100 * DAY);
    assert_eq!(world.truth(1, place), "whole", "written again");
    assert_eq!(world.counted(1), 3);
}

#[test]
fn a_flipped_bit_is_found_set_aside_and_repaired() {
    let mut world = kept_world();
    world.flip_bit(2, BOX).unwrap();
    assert_eq!(world.truth(2, BOX), "damaged");
    run(&mut world, 60 * DAY);
    assert_eq!(world.truth(2, BOX), "whole");
    assert!(
        !world.stores[BOX].aside.is_empty(),
        "the damaged file is kept aside, not deleted"
    );
    assert_eq!(world.counted(2), 3);
}

#[test]
fn a_dead_disk_is_only_away_until_its_new_disk_is_found_empty_and_filled() {
    let mut world = kept_world();
    world.kill_disk(PICTURES).unwrap();
    assert!(world.stores[PICTURES].lost && world.stores[BACKUP].lost);
    run(&mut world, DAY);
    // Away is never missing: the copies there were checked lately and still count.
    let place = (0..2)
        .find(|p| world.belief(1, *p) != Belief::None)
        .unwrap();
    assert!(matches!(world.belief(1, place), Belief::Verified { .. }));
    world.fit_new(PICTURES).unwrap();
    run(&mut world, 2 * DAY);
    for n in 1..=3 {
        assert_eq!(world.counted(n), 3, "the new disk is filled");
        let on_disk = [PICTURES, BACKUP]
            .iter()
            .filter(|p| world.truth(n, **p) == "whole")
            .count();
        assert!(on_disk >= 1, "keepsake {n} is back on the computer");
    }
}

#[test]
fn a_flood_leaves_the_drawer_and_the_house_is_filled_from_it() {
    let mut world = kept_world();
    world.flood(BOX).unwrap();
    assert_eq!(world.intact_copies(1), 1);
    run(&mut world, 50 * DAY);
    for n in 1..=3 {
        assert_eq!(world.counted(n), 3);
        assert_eq!(world.truth(n, DRAWER), "whole");
    }
}

#[test]
fn no_receipt_while_nothing_can_keep_the_journal() {
    let mut world = World::new(3);
    for place in [PICTURES, BACKUP, BOX, DRAWER] {
        world.set_plugged(place, false).unwrap();
    }
    world.offer(4);
    run(&mut world, DAY);
    assert!(
        !world.receipted.contains(&4),
        "nothing written, nothing promised"
    );
    world.set_plugged(BOX, true).unwrap();
    world.set_plugged(DRAWER, true).unwrap();
    run(&mut world, DAY);
    assert!(world.receipted.contains(&4));
}

#[test]
fn removal_waits_for_proof_from_another_house() {
    let mut world = kept_world();
    world.set_plugged(DRAWER, false).unwrap();
    world.approve_removal(1, BOX).unwrap();
    run(&mut world, 3 * DAY);
    assert_eq!(
        world.truth(1, BOX),
        "whole",
        "no witness across town, no removal"
    );
    world.set_plugged(DRAWER, true).unwrap();
    run(&mut world, DAY);
    assert_eq!(world.truth(1, BOX), "none");
    assert_eq!(world.belief(1, BOX), Belief::Removed);
}

#[test]
fn an_old_image_does_not_bring_back_what_was_removed() {
    let mut world = kept_world();
    world.approve_removal(1, BOX).unwrap();
    run(&mut world, DAY);
    assert_eq!(world.belief(1, BOX), Belief::Removed);
    // The image from the first New Year is older than every copy: restoring it empties the box.
    world.restore_image(BOX).unwrap();
    run(&mut world, 60 * DAY);
    assert_eq!(
        world.belief(1, BOX),
        Belief::Removed,
        "a removal is permanent"
    );
    assert_eq!(
        world.counted(2),
        3,
        "what the old image lost is written again"
    );
}

#[test]
fn after_a_crash_the_index_is_rebuilt_from_the_journals_byte_for_byte() {
    let mut world = kept_world();
    let before = world.index.bytes();
    world.crash_engine().unwrap();
    run(&mut world, 10_000);
    assert!(world.archive.as_ref().unwrap().is_running());
    assert_eq!(world.index.bytes(), before);
}

#[test]
fn a_box_that_lies_about_flushing_loses_its_copy_at_a_power_cut_and_it_is_noticed() {
    let mut world = World::new(5);
    world.set_lying(BOX, true).unwrap();
    world.offer(5);
    run(&mut world, DAY);
    world.power_cut(BOX).unwrap();
    run(&mut world, 60 * DAY);
    assert_eq!(world.counted(5), 3);
}

#[test]
fn counting_by_folder_restarts_the_archive_under_the_new_rule() {
    let mut world = kept_world();
    world.count_by(smriti_core::DomainLevel::Volume).unwrap();
    run(&mut world, DAY);
    assert!(world.archive.as_ref().unwrap().is_running());
    for n in 1..=3 {
        assert!(world.counted(n) >= 3);
    }
}

#[test]
fn the_report_is_json_with_every_keepsake_and_place() {
    let mut world = kept_world();
    let report = world.report(0);
    assert!(report.starts_with("{\"now\":"));
    assert_eq!(report.matches("\"belief\"").count(), 6 * 4);
    world.offer(6);
    assert!(world.report(world.note_seq).contains("\"notes\":[]"));
}
