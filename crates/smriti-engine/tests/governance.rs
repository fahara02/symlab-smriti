//! Governance on real folder places: placement policy, dry runs, named holds, retention, the
//! removal flows and their certificates. Each promise is attacked here; each was broken once on
//! purpose (docs/deliberate-breaks.md).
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

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use smriti_core::{
    CalendarMs, CopiesWanted, CopyState, Decision, DomainLevel, DurationMs, GovernError,
    GovernanceCommand, HoldName, HoldScope, LabelSelector, LabelTerm, Labels, LeavePlace, LeftCopy,
    LeftOut, LeftOutReason, LeftReason, ObjectId, PersonId, PersonOverride, PlacementRule,
    PlacementTarget, Policy, Reason, RemovalAsk, RemovalCause,
};
use smriti_core::{GovernanceKey, GovernanceSettingProblem, ViewState, removal_view_state};
use smriti_engine::{
    CertificateError, CertificateKey, Engine, EngineConfig, GovernanceError, KeyFileError,
    ManualHostClock, PlaceSpec, rebuild_governance, rebuild_index, verify_certificate,
    verify_certificate_bytes,
};
use smriti_layout::generator::{InventedChecker, invented_config};
use support::*;

const START_MS: u64 = 1_800_000_000_000;
const TODAY: CalendarMs = CalendarMs(1_900_000_000_000);
const DAY: u64 = 86_400_000;

fn person(name: &str) -> PersonId {
    PersonId::new(name).unwrap()
}

fn why(text: &str) -> Reason {
    Reason::new(text).unwrap()
}

fn hold(name: &str) -> HoldName {
    HoldName::new(name).unwrap()
}

/// An engine over `config` that kept a small invented tree; its objects, sorted.
fn engine_with(work: &Path, config: &EngineConfig) -> (Engine, Vec<ObjectId>) {
    let (root, _) = tree(work, "tree", plain(17, 6));
    let clock = ManualHostClock::new(START_MS);
    let mut engine = Engine::open(config, Box::new(clock)).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    assert!(objects.len() >= 4);
    // No holding area unless a test asks for one: removals are purged at once.
    let who = (person("keeper-a"), why("purge at once in these tests"));
    engine
        .set_governance_setting((GovernanceKey::PurgeWaitMs, 0), who, TODAY)
        .unwrap();
    (engine, objects)
}

fn set_policy(approvers_min: u8, rules: Vec<PlacementRule>) -> GovernanceCommand {
    GovernanceCommand::SetPolicy {
        policy: Policy {
            rules,
            approvers_min,
        },
        by: person("keeper-a"),
        reason: why("the policy of the year"),
    }
}

fn retention(object: ObjectId, until: CalendarMs) -> GovernanceCommand {
    GovernanceCommand::SetRetention {
        object,
        until,
        by: person("keeper-a"),
    }
}

fn expire(object: ObjectId, approvers: &[&str]) -> GovernanceCommand {
    GovernanceCommand::Remove(RemovalAsk {
        object,
        cause: RemovalCause::EndOfRetention,
        approvers: approvers.iter().map(|name| person(name)).collect(),
        unreachable_override: None,
    })
}

fn state(engine: &Engine, object: ObjectId, n: u8) -> Option<CopyState> {
    engine.record(object).unwrap().unwrap().copy_at(place(n))
}

fn removed_everywhere(engine: &Engine, object: ObjectId, places: &[u8]) -> bool {
    places
        .iter()
        .all(|n| state(engine, object, *n) == Some(CopyState::Removed))
}

/// Everything a dry run could change: the files of every place and of the engine's folder, the
/// live index, the book and the journal's head.
fn everything(work: &Path, engine: &Engine) -> (String, Vec<u8>, Vec<u8>, String) {
    let files = format!("{:?}", fingerprint(work));
    let head = format!("{:?}", engine.archive().head());
    (
        files,
        engine.index().bytes(),
        engine.governance().to_bytes(),
        head,
    )
}

// covers: REQ-GOV-001, REQ-GOV-002, REQ-GOV-003
#[test]
fn a_dry_run_reports_counts_bytes_reasons_and_the_picture_and_changes_nothing() {
    let work = fresh_folder("dry-run");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let (first, second) = (objects[0], objects[1]);
    let setup = vec![
        set_policy(2, Vec::new()),
        retention(first, CalendarMs(TODAY.0 - DAY)),
        retention(second, CalendarMs(TODAY.0 - DAY)),
    ];
    engine.govern(&setup, TODAY).unwrap();
    let commands = vec![
        expire(first, &["keeper-a", "keeper-b"]),
        expire(second, &["keeper-a", "keeper-a"]),
        expire(objects[2], &["keeper-a", "keeper-b"]),
    ];
    let before = everything(&work, &engine);
    let report = engine.dry_run(&commands, TODAY).unwrap();
    assert_eq!(
        everything(&work, &engine),
        before,
        "the dry run had an effect"
    );
    let size = engine.record(first).unwrap().unwrap().size.0;
    // The authorization and, with no holding area, its purge begun.
    assert_eq!(report.facts, 2);
    assert_eq!(report.copies_removed, 3);
    assert_eq!(report.objects_removed_everywhere, 1);
    assert_eq!(report.bytes_freed.0, 3 * size);
    let mut expected = vec![
        LeftOut {
            object: second,
            reason: LeftOutReason::TooFewApprovers,
        },
        LeftOut {
            object: objects[2],
            reason: LeftOutReason::NoRetention,
        },
    ];
    expected.sort();
    assert_eq!(report.left_out, expected);
    assert_eq!(report.before.objects, objects.len() as u64);
    assert_eq!(report.after.objects, objects.len() as u64 - 1);
    // No medium is declared: every object is short of media, before and after.
    assert_eq!(report.before.short_of_media, objects.len() as u64);

    // The real run does what the dry run said.
    let outcome = engine.govern(&commands, TODAY).unwrap();
    assert_eq!(outcome.approvals.len() as u64, report.copies_removed);
    assert!(removed_everywhere(&engine, first, &[1, 2, 3]));
    assert_eq!(
        state(&engine, second, 1).map(|s| s.at().is_some()),
        Some(true)
    );
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-004, REQ-GOV-005
#[test]
fn named_holds_block_removal_by_object_and_by_selector_until_released() {
    let work = fresh_folder("holds");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let (first, second) = (objects[0], objects[1]);
    let mut labels: BTreeMap<ObjectId, Labels> = BTreeMap::new();
    labels.insert(second, Labels::from([("series".into(), "b".into())]));
    engine.set_label_lookup(Box::new(labels));
    let series_b = HoldScope::Selector(LabelSelector {
        terms: vec![LabelTerm::Equals {
            key: "series".into(),
            value: "b".into(),
        }],
    });
    let set = |name: &str, scope: HoldScope| GovernanceCommand::SetHold {
        name: hold(name),
        scope,
        by: person("keeper-b"),
        reason: why("asked to keep"),
    };
    engine
        .govern(
            &[
                retention(first, TODAY),
                retention(second, TODAY),
                set("keep-one", HoldScope::Object(first)),
                set("keep-series", series_b.clone()),
            ],
            TODAY,
        )
        .unwrap();
    let outcome = engine
        .govern(
            &[expire(first, &["keeper-a"]), expire(second, &["keeper-a"])],
            TODAY,
        )
        .unwrap();
    assert!(outcome.approvals.is_empty());
    for object in [first, second] {
        let held = LeftOut {
            object,
            reason: LeftOutReason::Held,
        };
        assert!(outcome.left_out.contains(&held), "{:?}", outcome.left_out);
        assert!(matches!(
            state(&engine, object, 1),
            Some(CopyState::Verified { .. })
        ));
    }
    let due = engine.due(TODAY);
    assert!(due.iter().all(|entry| entry.held));

    // A removal approved by the older door, bypassing governance, is still refused at the wish.
    engine
        .decide(Decision::ApproveRemoval {
            object: second,
            place: place(1),
        })
        .unwrap();
    assert!(matches!(
        state(&engine, second, 1),
        Some(CopyState::Verified { .. })
    ));
    assert!(super_copy_present(&engine, second, 1));

    // Released, the holds stop nothing.
    let release = GovernanceCommand::ReleaseHold {
        name: hold("keep-one"),
        scope: HoldScope::Object(first),
        by: person("keeper-b"),
        reason: why("done"),
    };
    let twice = engine.dry_run(&[release.clone(), release.clone()], TODAY);
    assert!(matches!(
        twice,
        Err(GovernanceError::Plan(
            smriti_core::GovernError::HoldNotFound(_)
        ))
    ));
    engine
        .govern(&[release, expire(first, &["keeper-a"])], TODAY)
        .unwrap();
    assert!(removed_everywhere(&engine, first, &[1, 2, 3]));
    fs::remove_dir_all(&work).unwrap();
}

fn super_copy_present(engine: &Engine, object: ObjectId, n: u8) -> bool {
    copy_hash(engine.place(place(n)).unwrap(), object) == Some(object)
}

// covers: REQ-GOV-006
#[test]
fn approvers_are_counted_once_each_and_recorded() {
    let work = fresh_folder("approvers");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    engine
        .govern(&[set_policy(2, Vec::new()), retention(first, TODAY)], TODAY)
        .unwrap();
    let outcome = engine
        .govern(
            &[expire(first, &["keeper-a", "keeper-a", "keeper-a"])],
            TODAY,
        )
        .unwrap();
    assert!(outcome.approvals.is_empty());
    assert_eq!(outcome.left_out[0].reason, LeftOutReason::TooFewApprovers);
    let report = engine
        .dry_run(
            &[expire(first, &["keeper-b", "keeper-a", "keeper-b"])],
            TODAY,
        )
        .unwrap();
    assert_eq!(report.copies_removed, 3);
    engine
        .govern(
            &[expire(first, &["keeper-b", "keeper-a", "keeper-b"])],
            TODAY,
        )
        .unwrap();
    let key = CertificateKey::from_seed([9; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    assert_eq!(
        issued[0].body.approvers,
        vec![person("keeper-a"), person("keeper-b")]
    );
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-007, REQ-GOV-010, REQ-GOV-021
#[test]
fn an_unreachable_copy_stops_a_removal_unless_a_person_decides_and_the_certificate_says_so() {
    let work = fresh_folder("unreachable");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    engine.govern(&[retention(first, TODAY)], TODAY).unwrap();
    engine.set_away(place(3)).unwrap();
    let outcome = engine
        .govern(&[expire(first, &["keeper-a"])], TODAY)
        .unwrap();
    assert_eq!(outcome.left_out[0].reason, LeftOutReason::CopyUnreachable);
    let decided = GovernanceCommand::Remove(RemovalAsk {
        object: first,
        cause: RemovalCause::EndOfRetention,
        approvers: vec![person("keeper-a")],
        unreachable_override: Some(PersonOverride {
            by: person("keeper-c"),
            reason: why("the far disk is lost"),
        }),
    });
    // The setting starts on the safe side: a person's decision to go on is refused.
    assert!(!engine.governance().allow_unreachable_override());
    let refused = engine.dry_run(std::slice::from_ref(&decided), TODAY);
    assert!(matches!(
        refused,
        Err(GovernanceError::Plan(GovernError::OverrideNotAllowed))
    ));
    let refused = engine.govern(std::slice::from_ref(&decided), TODAY);
    assert!(matches!(
        refused,
        Err(GovernanceError::Plan(GovernError::OverrideNotAllowed))
    ));
    let allow = GovernanceCommand::SetUnreachableOverride {
        allowed: true,
        by: person("keeper-c"),
        reason: why("a disk of the far site is lost"),
    };
    engine.govern(&[allow], TODAY).unwrap();
    assert!(engine.governance().allow_unreachable_override());
    let outcome = engine.govern(&[decided], TODAY).unwrap();
    assert_eq!(outcome.approvals.len(), 2);
    assert!(removed_everywhere(&engine, first, &[1, 2]));
    let key = CertificateKey::from_seed([3; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    assert_eq!(issued.len(), 1);
    assert_eq!(
        issued[0].body.left,
        vec![LeftCopy {
            place: place(3),
            reason: LeftReason::Unreachable
        }]
    );
    assert!(issued[0].body.unreachable_override.is_some());
    let book = rebuild_governance(&config.places, &config.settings).unwrap();
    assert!(book.allow_unreachable_override());
    assert_eq!(book.to_bytes(), engine.governance().to_bytes());
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-001, REQ-GOV-011, REQ-GOV-012, REQ-GOV-013
#[test]
fn a_certificate_is_deterministic_kept_in_the_journal_and_fails_after_any_edit() {
    let work = fresh_folder("certificate");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    let keys = work.join("keys");
    fs::create_dir_all(&keys).unwrap();
    fs::write(keys.join("signer"), format!("{}\n", "4a".repeat(32))).unwrap();
    fs::write(work.join("place-1").join("signer"), [7_u8; 32]).unwrap();
    let on_place = engine.load_certificate_key(&work.join("place-1").join("signer"));
    fs::remove_file(work.join("place-1").join("signer")).unwrap();
    assert!(matches!(
        on_place,
        Err(GovernanceError::KeyFile(KeyFileError::OnPlace(_)))
    ));
    let key = engine.load_certificate_key(&keys.join("signer")).unwrap();
    assert_eq!(
        key.public_key(),
        CertificateKey::from_seed([0x4a; 32]).public_key()
    );
    engine
        .govern(
            &[retention(first, TODAY), expire(first, &["keeper-a"])],
            TODAY,
        )
        .unwrap();
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    assert_eq!(issued.len(), 1);
    let certificate = issued[0].clone();
    let size = engine.record(first).unwrap().unwrap().size;
    assert_eq!(certificate.body.object, first);
    assert_eq!(
        certificate.body.removed_from,
        vec![place(1), place(2), place(3)]
    );
    assert_eq!(certificate.body.bytes_freed.0, size.0 * 3);
    assert!(certificate.body.journal_head.is_some());
    assert!(engine.issue_certificates(&key, TODAY).unwrap().is_empty());
    assert_eq!(
        engine.certificates(first).unwrap(),
        vec![certificate.clone()]
    );
    let trusted = key.public_key();
    verify_certificate(&certificate, Some(&trusted)).unwrap();
    let bytes = certificate.to_bytes();
    assert_eq!(
        verify_certificate_bytes(&bytes, Some(&trusted)).unwrap(),
        certificate
    );
    assert_eq!(
        verify_certificate(&certificate, Some(&[1; 32])),
        Err(CertificateError::UntrustedKey)
    );
    let mut edited = certificate.clone();
    edited.body.size.0 += 1;
    assert_eq!(
        verify_certificate(&edited, None),
        Err(CertificateError::BadSignature)
    );
    let mut edited = certificate.clone();
    edited.body.approvers.push(person("keeper-z"));
    assert_eq!(
        verify_certificate(&edited, None),
        Err(CertificateError::BadSignature)
    );
    let mut edited = certificate.clone();
    edited.body.issued_at.0 += 1;
    assert_eq!(
        verify_certificate(&edited, None),
        Err(CertificateError::BadSignature)
    );
    for at in 0..bytes.len() {
        let mut flipped = bytes.clone();
        flipped[at] ^= 0x01;
        assert!(
            verify_certificate_bytes(&flipped, None).is_err(),
            "byte {at}"
        );
    }
    // The same removal signed again by the same key gives the same bytes.
    assert_eq!(key.sign(certificate.body.clone()), certificate);
    let book = rebuild_governance(&config.places, &config.settings).unwrap();
    assert_eq!(book.to_bytes(), engine.governance().to_bytes());
    let index = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(index.bytes(), engine.index().bytes());
    fs::remove_dir_all(&work).unwrap();
}

/// Places 1 and 2 at site 1, place 3 at site 2, and place 4 at site 2 on its own device,
/// offline-only; four copies wanted.
fn four_places(work: &Path) -> EngineConfig {
    let mut config = three_places(work);
    let mut offline = PlaceSpec::new(work.join("place-4"), place(4), nodes(2, 4));
    offline.offline_only = true;
    config.places.push(offline);
    config.settings.copies_target = 4;
    config
}

fn leave_rule(not_before: CalendarMs) -> PlacementRule {
    PlacementRule {
        selector: LabelSelector::every(),
        target: PlacementTarget {
            copies: vec![CopiesWanted {
                level: DomainLevel::Device,
                media: None,
                count: 3,
            }],
            leave: Some(LeavePlace {
                place: place(1),
                not_before,
                copies_elsewhere: 3,
            }),
            retain_for: Some(DurationMs(10 * DAY)),
            ..PlacementTarget::default()
        },
        protective: false,
    }
}

fn leave(object: ObjectId) -> GovernanceCommand {
    GovernanceCommand::Remove(RemovalAsk {
        object,
        cause: RemovalCause::LeavePlace(place(1)),
        approvers: vec![person("keeper-a")],
        unreachable_override: None,
    })
}

// covers: REQ-GOV-008, REQ-GOV-009, REQ-GOV-014
#[test]
fn a_place_is_left_only_after_its_moment_with_copies_elsewhere_one_offline_and_no_protection() {
    let work = fresh_folder("leave");
    let config = four_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let (first, second) = (objects[0], objects[1]);
    assert!(matches!(
        state(&engine, first, 4),
        Some(CopyState::Verified { .. })
    ));
    let later = CalendarMs(TODAY.0 + DAY);
    engine
        .govern(&[set_policy(1, vec![leave_rule(later)])], TODAY)
        .unwrap();
    let outcome = engine.govern(&[leave(first)], TODAY).unwrap();
    assert_eq!(outcome.left_out[0].reason, LeftOutReason::LeaveNotYet);
    let outcome = engine.govern(&[leave(first)], later).unwrap();
    assert_eq!(outcome.approvals, vec![(first, place(1))]);
    assert_eq!(state(&engine, first, 1), Some(CopyState::Removed));
    assert!(matches!(
        state(&engine, first, 4),
        Some(CopyState::Verified { .. })
    ));

    // The policy gives retention to objects without one.
    engine
        .govern(&[GovernanceCommand::ApplyRetentionPolicy], later)
        .unwrap();
    let until = engine
        .record(second)
        .unwrap()
        .unwrap()
        .governance
        .retention_until;
    assert_eq!(until, Some(CalendarMs(later.0 + 10 * DAY)));

    // A protective rule wins over the rule that leaves.
    let keep = PlacementRule {
        protective: true,
        ..PlacementRule::default()
    };
    engine
        .govern(&[set_policy(1, vec![leave_rule(later), keep])], later)
        .unwrap();
    let outcome = engine.govern(&[leave(second)], later).unwrap();
    assert_eq!(outcome.left_out[0].reason, LeftOutReason::Protected);
    assert!(matches!(
        state(&engine, second, 1),
        Some(CopyState::Verified { .. })
    ));

    // Without the offline copy there is nothing to leave with.
    engine
        .govern(&[set_policy(1, vec![leave_rule(later)])], later)
        .unwrap();
    engine.set_away(place(4)).unwrap();
    let report = engine.dry_run(&[leave(second)], later).unwrap();
    assert_eq!(report.left_out[0].reason, LeftOutReason::CopyUnreachable);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-015
#[test]
fn the_due_list_is_in_order_of_the_end_then_the_object() {
    let work = fresh_folder("due");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let ends = [3, 1, 1, 9];
    let commands: Vec<GovernanceCommand> = objects
        .iter()
        .zip(ends)
        .rev()
        .map(|(object, days)| retention(*object, CalendarMs(TODAY.0 - DAY * (10 - days))))
        .collect();
    engine.govern(&commands, TODAY).unwrap();
    let due = engine.due(CalendarMs(TODAY.0 - DAY * 2));
    let listed: Vec<ObjectId> = due.iter().map(|entry| entry.object).collect();
    let mut first_two = [objects[1], objects[2]];
    first_two.sort();
    assert_eq!(listed, vec![first_two[0], first_two[1], objects[0]]);
    assert!(due.windows(2).all(|pair| pair[0] <= pair[1]));
    fs::remove_dir_all(&work).unwrap();
}

fn wait(days: u64) -> GovernanceCommand {
    GovernanceCommand::SetSetting {
        key: GovernanceKey::PurgeWaitMs,
        value: days * DAY,
        by: person("keeper-a"),
        reason: why("a holding area"),
    }
}

// covers: REQ-GOV-023
#[test]
fn an_approved_removal_waits_in_the_holding_area_can_be_cancelled_and_is_purged_after() {
    let work = fresh_folder("holding");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    engine
        .govern(&[wait(30), retention(first, TODAY)], TODAY)
        .unwrap();
    let outcome = engine
        .govern(&[expire(first, &["keeper-a"])], TODAY)
        .unwrap();
    assert!(outcome.approvals.is_empty(), "nothing is removed at once");
    let record = engine.record(first).unwrap().unwrap();
    assert!(matches!(
        state(&engine, first, 1),
        Some(CopyState::Verified { .. })
    ));
    let held = removal_view_state(&record, place(1));
    assert_eq!(
        held,
        ViewState::HeldForPurge {
            until: CalendarMs(TODAY.0 + 30 * DAY)
        }
    );
    // Out of every count: the 3-2-1 picture no longer counts the object.
    let picture = engine.dry_run(&[], TODAY).unwrap();
    assert_eq!(picture.before.objects, objects.len() as u64 - 1);
    // Purging before the wait ends does nothing; a person cancels, and the copies come back.
    let early = engine
        .govern(&[GovernanceCommand::PurgeDue], TODAY)
        .unwrap();
    assert!(early.approvals.is_empty());
    let cancel = GovernanceCommand::CancelRemoval {
        object: first,
        by: person("keeper-b"),
        reason: why("still needed"),
    };
    engine.govern(std::slice::from_ref(&cancel), TODAY).unwrap();
    let record = engine.record(first).unwrap().unwrap();
    assert_eq!(removal_view_state(&record, place(1)), ViewState::Kept);
    assert!(matches!(
        engine.govern(&[cancel], TODAY),
        Err(GovernanceError::Plan(GovernError::NothingToCancel(_)))
    ));
    // Approved again; after the wait the purge runs, with its proof checked again.
    engine
        .govern(&[expire(first, &["keeper-a"])], TODAY)
        .unwrap();
    let later = CalendarMs(TODAY.0 + 31 * DAY);
    let purged = engine
        .govern(&[GovernanceCommand::PurgeDue], later)
        .unwrap();
    assert_eq!(purged.approvals.len(), 3);
    assert!(removed_everywhere(&engine, first, &[1, 2, 3]));
    let key = CertificateKey::from_seed([5; 32]);
    let issued = engine.issue_certificates(&key, later).unwrap();
    assert_eq!(issued[0].body.authorized_at, TODAY);
    assert_eq!(issued[0].body.purge_started_at, later);
    let book = rebuild_governance(&config.places, &config.settings).unwrap();
    assert_eq!(book.to_bytes(), engine.governance().to_bytes());
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-024
#[test]
fn a_witness_damaged_during_the_hold_refuses_the_purge() {
    let work = fresh_folder("holding-damage");
    let config = four_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    engine
        .govern(&[set_policy(1, Vec::new()), wait(30)], TODAY)
        .unwrap();
    let outcome = engine.govern(&[leave(first)], TODAY).unwrap();
    assert!(outcome.left_out.is_empty(), "{:?}", outcome.left_out);
    // Every witness is damaged during the wait; only the copy being left is whole.
    for n in [2, 3, 4] {
        fs::write(
            content_path(&work.join(format!("place-{n}")), first),
            b"damaged",
        )
        .unwrap();
    }
    let later = CalendarMs(TODAY.0 + 31 * DAY);
    engine
        .govern(&[GovernanceCommand::PurgeDue], later)
        .unwrap();
    // The purge stops at its witnesses' fresh check: the witnesses it checked are recorded
    // damaged, the copy at place 1 is not removed, and the removal waits, saying why. (The
    // damaged witnesses are repaired once the removal's own holds on them have run out.)
    let damaged = [2, 3, 4]
        .iter()
        .filter(|n| matches!(state(&engine, first, **n), Some(CopyState::Damaged { .. })))
        .count();
    assert!(
        damaged >= 2,
        "the witnesses checked afresh were found damaged: {damaged}"
    );
    assert!(matches!(
        state(&engine, first, 1),
        Some(CopyState::Verified { .. })
    ));
    assert!(
        super_copy_present(&engine, first, 1),
        "the copy at place 1 stays"
    );
    assert_eq!(
        engine.report().removal_waiting.get(&first).copied(),
        Some("too few checked copies on other devices")
    );
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-025
#[test]
fn a_hold_set_during_the_wait_stops_the_purge() {
    let work = fresh_folder("holding-hold");
    let config = four_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let first = objects[0];
    engine
        .govern(&[set_policy(1, Vec::new()), wait(30)], TODAY)
        .unwrap();
    let outcome = engine.govern(&[leave(first)], TODAY).unwrap();
    assert!(outcome.left_out.is_empty(), "{:?}", outcome.left_out);
    let set = GovernanceCommand::SetHold {
        name: hold("review"),
        scope: HoldScope::Object(first),
        by: person("keeper-b"),
        reason: why("a question came in"),
    };
    engine.govern(&[set], TODAY).unwrap();
    let later = CalendarMs(TODAY.0 + 31 * DAY);
    let purged = engine
        .govern(&[GovernanceCommand::PurgeDue], later)
        .unwrap();
    assert!(purged.approvals.is_empty(), "nothing removed under a hold");
    assert_eq!(
        purged
            .left_out
            .iter()
            .find(|left| left.object == first)
            .map(|left| left.reason),
        Some(LeftOutReason::Held),
        "{:?}",
        purged.left_out
    );
    assert!(matches!(
        state(&engine, first, 1),
        Some(CopyState::Verified { .. })
    ));
    assert!(super_copy_present(&engine, first, 1));
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-GOV-022
#[test]
fn a_setting_changed_mid_run_takes_effect_at_once_and_replays_to_the_same_state() {
    let work = fresh_folder("settings");
    let config = three_places(&work);
    let (mut engine, objects) = engine_with(&work, &config);
    let set = |name: &str, object: ObjectId| GovernanceCommand::SetHold {
        name: hold(name),
        scope: HoldScope::Object(object),
        by: person("keeper-b"),
        reason: why("asked"),
    };
    let who = || (person("keeper-a"), why("fewer holds this year"));
    assert_eq!(engine.governance_setting(GovernanceKey::HoldsMax), 4_096);
    engine
        .set_governance_setting((GovernanceKey::HoldsMax, 1), who(), TODAY)
        .unwrap();
    engine.govern(&[set("first", objects[0])], TODAY).unwrap();
    let refused = engine.govern(&[set("second", objects[1])], TODAY);
    assert!(matches!(
        refused,
        Err(GovernanceError::Plan(GovernError::TooManyHolds))
    ));
    let out_of_range = engine.set_governance_setting((GovernanceKey::HoldsMax, 0), who(), TODAY);
    assert!(matches!(
        out_of_range,
        Err(GovernanceError::Plan(GovernError::Setting(
            GovernanceSettingProblem::OutOfRange { .. }
        )))
    ));
    engine
        .set_governance_setting((GovernanceKey::HoldsMax, 2), who(), TODAY)
        .unwrap();
    engine.govern(&[set("second", objects[1])], TODAY).unwrap();
    // The 3-2-1 picture reads its thresholds from the settings in force.
    let before = engine.dry_run(&[], TODAY).unwrap();
    assert_eq!(before.before.short_of_copies, 0);
    engine
        .set_governance_setting((GovernanceKey::PictureCopiesMin, 4), who(), TODAY)
        .unwrap();
    let after = engine.dry_run(&[], TODAY).unwrap();
    assert_eq!(after.before.short_of_copies, objects.len() as u64);
    let book = rebuild_governance(&config.places, &config.settings).unwrap();
    assert_eq!(book.settings().get(GovernanceKey::HoldsMax), 2);
    assert_eq!(book.settings().get(GovernanceKey::PictureCopiesMin), 4);
    assert_eq!(book.to_bytes(), engine.governance().to_bytes());
    fs::remove_dir_all(&work).unwrap();
}
