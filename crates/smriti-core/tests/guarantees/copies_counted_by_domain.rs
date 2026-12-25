//! Guarantee 4, Copies counted by what fails together: a copy counts once per distinct domain
//! node at the counting level, and only if verified within its place's maximum age. This file
//! declares tricky trees (two folders on one disk, a place with no declared path, a stale
//! check) and checks the count and the repair that follows it.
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

fn table(spots: &[Spot]) -> PlaceTable {
    let mut table = PlaceTable::default();
    for command in declarations(spots) {
        match command {
            Command::DeclareDomain(node) => table.apply(&Fact::DomainDeclared(node)),
            Command::DeclarePlace(declared) => table.apply(&Fact::PlaceDeclared(declared)),
            _ => {}
        }
    }
    table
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

// covers: REQ-COUNT-001, REQ-COUNT-002
#[test]
fn two_folders_on_one_disk_count_once_at_the_device_level() {
    let table = table(&four_places());
    let record = verified_at(&[1, 2], 10);
    let now = TimeMs(20);
    assert_eq!(valid_count(&record, &table, DomainLevel::Device, now), 1);
    assert_eq!(valid_count(&record, &table, DomainLevel::Volume, now), 2);
    assert_eq!(valid_count(&record, &table, DomainLevel::Site, now), 1);
    let record = verified_at(&[1, 2, 3, 4], 10);
    assert_eq!(valid_count(&record, &table, DomainLevel::Device, now), 3);
    assert_eq!(valid_count(&record, &table, DomainLevel::Site, now), 2);
}

// covers: REQ-COUNT-002
#[test]
fn a_place_without_a_declared_path_counts_for_nothing() {
    let mut spots = four_places();
    spots.truncate(1);
    let table = table(&spots);
    let record = verified_at(&[1, 9], 10);
    assert_eq!(
        valid_count(&record, &table, DomainLevel::Device, TimeMs(20)),
        1
    );
}

// covers: REQ-COUNT-001
#[test]
fn a_check_older_than_its_places_age_stops_counting() {
    let table = table(&four_places());
    let record = verified_at(&[1, 3, 4], 0);
    assert_eq!(
        valid_count(&record, &table, DomainLevel::Device, TimeMs(30 * DAY_MS)),
        3
    );
    assert_eq!(
        valid_count(
            &record,
            &table,
            DomainLevel::Device,
            TimeMs(30 * DAY_MS + 1)
        ),
        0
    );
}

// covers: REQ-COUNT-003
#[test]
fn repair_fills_distinct_devices_and_never_a_second_folder_on_one_disk() {
    let mut world = World::new(Config::calm(5, four_places(), 4));
    world.start();
    for n in 1..=4 {
        world.offer(n);
    }
    world.run_until(10 * DAY_MS);
    for n in 1..=4 {
        let record = &world.index.objects[&object(n)];
        let at = |p: u8| matches!(record.copy_at(place(p)), Some(CopyState::Verified { .. }));
        let count = valid_count(
            record,
            &world.index.places,
            DomainLevel::Device,
            world.host_now(),
        );
        assert_eq!(count, 3, "{record:?}");
        assert!(
            !(at(1) && at(2)),
            "two folders on one disk hold {n}: {record:?}"
        );
    }
    world.final_checks();
}

// covers: REQ-COUNT-003
#[test]
fn the_repair_scan_gives_fewest_valid_copies_first_then_the_oldest_check() {
    let table = table(&four_places());
    let one_old = verified_at(&[1], 5);
    let one_new = verified_at(&[3], 9);
    let two = verified_at(&[1, 3], 1);
    let rank =
        |record: &ObjectRecord| repair_rank(record, &table, (DomainLevel::Device, 3), TimeMs(10));
    assert!(rank(&one_old) < rank(&one_new));
    assert!(rank(&one_new) < rank(&two));
    assert_eq!(rank(&verified_at(&[1, 3, 4], 9)), None);
}

/// Runs a fixed script on an archive whose places and nodes have the given yearly rates; the
/// wishes it gave, and the loss chance of every object at the end.
fn scripted(rates: (u64, u64, u64)) -> (Vec<WishKind>, Vec<PartsPerBillion>) {
    let draft = small_settings(1);
    let (mut archive, _) = Archive::open(check(&draft), StandHash, TimeMs(1), Epoch(1));
    let mut bench_index = support::index::Index::default();
    let mut wishes = Vec::new();
    let mut pending: std::collections::VecDeque<Wish> = std::collections::VecDeque::new();
    let mut now = 1;
    let mut commands: Vec<Command> = vec![Command::Merge(MergeInput::End)];
    for command in declarations(&five_places()) {
        commands.push(match command {
            Command::DeclareDomain(mut node) => {
                node.shock_ppb_year = PartsPerBillion(rates.0);
                Command::DeclareDomain(node)
            }
            Command::DeclarePlace(mut declared) => {
                declared.failure_ppb_year = PartsPerBillion(rates.1);
                declared.damage_ppb_year = PartsPerBillion(rates.2);
                Command::DeclarePlace(declared)
            }
            other => other,
        });
    }
    for spot in five_places() {
        commands.push(Command::Place(PlaceChange::Attached {
            place: spot.place,
            holder_boot: 1,
        }));
    }
    for n in 1..=4 {
        commands.push(Command::Accept(incoming(n)));
    }
    commands.push(Command::Decide(Decision::ApproveRemoval {
        object: object(1),
        place: place(1),
    }));
    for command in commands {
        now += 1;
        let step = archive.step(TimeMs(now), &command);
        bench_index.take_step(&step);
        pending.extend(step.wishes);
    }
    for round in 0..3_000 {
        let Some(wish) = pending.pop_front() else {
            if round < 2_000 {
                now += 40 * DAY_MS;
                let step = archive.step(TimeMs(now), &Command::Tick);
                bench_index.take_step(&step);
                pending.extend(step.wishes);
                if pending.is_empty() {
                    break;
                }
                continue;
            }
            break;
        };
        wishes.push(match &wish.kind {
            // The journal's bytes hold the declared rates themselves; what is appended where is
            // compared, not the bytes.
            WishKind::AppendJournal { place, number, .. } => WishKind::AppendJournal {
                place: *place,
                number: *number,
                bytes: Vec::new(),
            },
            kind => kind.clone(),
        });
        let answer = match &wish.kind {
            WishKind::Forget { .. } | WishKind::ReadJournals => continue,
            WishKind::Publish { .. } => WishAnswer::Published,
            WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                WishAnswer::Hashed(*object)
            }
            WishKind::Hold { duration, .. } => WishAnswer::Held {
                duration: *duration,
                holder_boot: 1,
            },
            WishKind::Remove { .. } => WishAnswer::Removed,
            WishKind::Scan {
                order,
                after,
                limit,
                as_of,
                at_places,
            } => bench_index.scan(&draft, (*order, *after, *limit, *as_of), at_places),
            WishKind::Fetch { object } => {
                WishAnswer::Fetched(bench_index.objects.get(object).cloned())
            }
            _ => WishAnswer::Done,
        };
        now += 3;
        let step = archive.step(
            TimeMs(now),
            &Command::Answer {
                wish: wish.id,
                answer,
            },
        );
        bench_index.take_step(&step);
        pending.extend(step.wishes);
    }
    let chances = bench_index
        .objects
        .values()
        .map(|record| loss_chance(record, &bench_index.places, TimeMs(now)))
        .collect();
    (wishes, chances)
}

// covers: REQ-RISK-002
#[test]
fn the_loss_risk_steers_nothing_whatever_the_rates() {
    let (calm, calm_chances) = scripted((0, 1_000, 0));
    let (wild, wild_chances) = scripted((900_000_000, 990_000_000, 500_000_000));
    assert!(calm.len() > 50);
    assert_eq!(calm, wild, "the same wishes, whatever the rates");
    assert_ne!(calm_chances, wild_chances, "the number itself does change");
    println!(
        "loss chance shown, in nines: {:?} and {:?}",
        calm_chances.iter().map(|c| nines(*c)).collect::<Vec<_>>(),
        wild_chances.iter().map(|c| nines(*c)).collect::<Vec<_>>()
    );
}

/// Device 0 (places 1 and 2) and device 1 (place 3) of site 0 declared as one striped set.
fn striped_site_0() -> DeviceGroup {
    DeviceGroup {
        device: device_id(0),
        arrangement: Arrangement::Striped,
        disks: vec![device_id(1)],
    }
}

// covers: REQ-COUNT-004
#[test]
fn disks_of_one_striped_set_count_as_one_device() {
    let mut table = table(&four_places());
    let record = verified_at(&[1, 3, 4], 10);
    let now = TimeMs(20);
    assert_eq!(valid_count(&record, &table, DomainLevel::Device, now), 3);
    table.apply(&Fact::DevicesGrouped(striped_site_0()));
    assert_eq!(valid_count(&record, &table, DomainLevel::Device, now), 2);
    assert_eq!(valid_count(&record, &table, DomainLevel::Volume, now), 3);
    assert_eq!(valid_count(&record, &table, DomainLevel::Site, now), 2);
    assert_eq!(
        table.node_at(place(3), DomainLevel::Device),
        Some(device_id(0))
    );
    assert_eq!(table.node_at(place(3), DomainLevel::Site), Some(site_id(0)));
    // The count never exceeds the distinct devices once disks are grouped.
    let all = verified_at(&[1, 2, 3, 4], 10);
    assert_eq!(valid_count(&all, &table, DomainLevel::Device, now), 2);
}

// covers: REQ-COUNT-004
#[test]
fn repair_never_puts_a_second_copy_on_one_striped_set() {
    let mut cfg = Config::calm(6, four_places(), 4);
    cfg.groups = vec![striped_site_0()];
    let mut world = World::new(cfg);
    world.start();
    for n in 1..=4 {
        world.offer(n);
    }
    world.run_until(10 * DAY_MS);
    for n in 1..=4 {
        let record = &world.index.objects[&object(n)];
        let on_set = [1, 2, 3]
            .into_iter()
            .filter(|p| matches!(record.copy_at(place(*p)), Some(CopyState::Verified { .. })))
            .count();
        let count = valid_count(
            record,
            &world.index.places,
            DomainLevel::Device,
            world.host_now(),
        );
        assert_eq!(count, 2, "{record:?}");
        assert_eq!(
            on_set, 1,
            "two copies on one striped set for {n}: {record:?}"
        );
    }
    world.final_checks();
}

// covers: REQ-COUNT-004
#[test]
fn groups_that_do_not_fit_the_tree_are_refused() {
    let mut spots = four_places();
    spots.push(Spot {
        place: place(5),
        site: 1,
        device: 3,
        volume: 4,
        can_hold: true,
        offline_only: false,
        check_age_ms: 30 * DAY_MS,
    });
    let mut bench = Bench::new(&small_settings(1), &spots);
    let group = |device: u32, disks: &[u32]| {
        Command::GroupDevices(DeviceGroup {
            device: DomainId(device),
            arrangement: Arrangement::Mirrored,
            disks: disks.iter().map(|disk| DomainId(*disk)).collect(),
        })
    };
    let refused = |problem| Answer::Refused(Refused::Declaration(problem));
    let wrong = refused(DeclarationProblem::WrongParent);
    // A disk at another site, a volume as a disk, a volume as the device, the device itself.
    assert_eq!(bench.step(group(200, &[202])).answer, wrong);
    assert_eq!(bench.step(group(200, &[300])).answer, wrong);
    assert_eq!(bench.step(group(300, &[201])).answer, wrong);
    assert_eq!(bench.step(group(200, &[200])).answer, wrong);
    // No disk, disks out of order.
    let out_of_range = refused(DeclarationProblem::OutOfRange);
    assert_eq!(bench.step(group(202, &[])).answer, out_of_range);
    assert_eq!(bench.step(group(202, &[203, 203])).answer, out_of_range);
    // A disk joins once; a group's device is no disk, and a disk heads no group.
    assert_eq!(bench.step(group(202, &[203])).answer, Answer::Taken);
    assert_eq!(
        bench.step(group(202, &[203])).answer,
        refused(DeclarationProblem::AlreadyDeclared)
    );
    assert_eq!(bench.step(group(203, &[202])).answer, wrong);
    assert_eq!(
        bench
            .archive
            .places()
            .node_at(place(5), DomainLevel::Device),
        Some(DomainId(202))
    );
}

// Deliberate break (groups): in crates/smriti-core/src/model/places.rs, `node_at` ignores the
//   groups: "Some(self.members.get(&disk).map_or(disk, |m| m.device))" becomes "Some(disk)".
// Result recorded in docs/deliberate-breaks.md.

// Deliberate break: in crates/smriti-core/src/ledger/count.rs, count folders:
//   in `valid_nodes`, ".filter_map(|copy| table.node_at(copy.place, level))" becomes
//   ".filter_map(|copy| table.node_at(copy.place, DomainLevel::Volume))".
// Result recorded in docs/deliberate-breaks.md.
