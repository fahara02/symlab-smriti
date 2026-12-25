//! Governance in the core: selectors, the policy read for an object, removal authorization (holds,
//! approvers, reachability, guarantee 5's floor), the planner and its dry run, the encoding of
//! governance facts, and the named hold that stops the core's own removal. Pure functions over
//! invented records; the engine's file `governance.rs` runs the same promises on real places.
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
#![allow(clippy::too_many_lines, clippy::cognitive_complexity)]
#![allow(clippy::wildcard_enum_match_arm, clippy::let_underscore_must_use)]
#![allow(
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity
)]

#[path = "../support/mod.rs"]
mod support;

use std::collections::BTreeMap;

use smriti_core::*;
use support::setup::*;

const TODAY: CalendarMs = CalendarMs(1_900_000_000_000);
const NOW: TimeMs = TimeMs(10 * DAY_MS);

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

/// Five places on four devices at three sites; place 4 offline-only.
fn spots() -> Vec<Spot> {
    let mut spots = five_places();
    spots[3].offline_only = true;
    spots
}

fn person(name: &str) -> PersonId {
    PersonId::new(name).unwrap()
}

/// An object with a fresh copy at each of `places`.
fn record(n: u64, places: &[u8]) -> ObjectRecord {
    let mut record = ObjectRecord::new(object(n), ByteCount(1_000 + n), None);
    for p in places {
        record.apply(&Fact::Stored {
            object: object(n),
            place: place(*p),
            at: TimeMs(9 * DAY_MS),
        });
    }
    record
}

fn govern(record: &mut ObjectRecord, fact: GovernanceFact) {
    record.apply(&Fact::Governance(Box::new(fact)));
}

/// Place 4 is offline; media are not described.
struct Offline;

impl PlaceMedia for Offline {
    fn media(&self, _place: PlaceId) -> MediaKind {
        MediaKind::Unknown
    }
    fn offline(&self, place: PlaceId) -> bool {
        place == support::setup::place(4)
    }
}

struct Source(BTreeMap<ObjectId, ObjectRecord>);

impl RecordSource for Source {
    fn record(&self, object: ObjectId) -> Option<ObjectRecord> {
        self.0.get(&object).cloned()
    }
    fn object_ids(&self) -> Vec<ObjectId> {
        self.0.keys().copied().collect()
    }
}

fn estate<'a>(
    table: &'a PlaceTable,
    book: &'a GovernanceBook,
    reachable: &'a [PlaceId],
) -> Estate<'a> {
    Estate {
        table,
        book,
        media: &Offline,
        reachable,
        home: place(1),
        now: NOW,
        today: TODAY,
        floor: RemovalRule {
            devices_min: 2,
            other_sites_min: 1,
        },
    }
}

fn ask(n: u64, cause: RemovalCause, approvers: &[&str]) -> RemovalAsk {
    RemovalAsk {
        object: object(n),
        cause,
        approvers: approvers.iter().map(|name| person(name)).collect(),
        unreachable_override: None,
    }
}

fn all_places() -> Vec<PlaceId> {
    (1..=5).map(place).collect()
}

fn ended(record: &mut ObjectRecord) {
    let fact = GovernanceFact::RetentionSet {
        object: record.object,
        until: TODAY,
        source: RetentionSource::Person(person("keeper-a")),
    };
    govern(record, fact);
}

fn label(key: &str, value: &str) -> Labels {
    Labels::from([(key.to_owned(), value.to_owned())])
}

// covers: REQ-GOV-016
#[test]
fn a_selector_is_an_and_of_equals_and_exists_and_empty_matches_all() {
    let labels = Labels::from([
        ("series".to_owned(), "b".to_owned()),
        ("year".to_owned(), "2031".to_owned()),
    ]);
    let equals = |key: &str, value: &str| LabelTerm::Equals {
        key: key.into(),
        value: value.into(),
    };
    let exists = |key: &str| LabelTerm::Exists { key: key.into() };
    assert!(LabelSelector::every().matches(&Labels::new()));
    let both = LabelSelector {
        terms: vec![equals("series", "b"), exists("year")],
    };
    assert!(both.matches(&labels));
    let wrong = LabelSelector {
        terms: vec![equals("series", "b"), exists("colour")],
    };
    assert!(!wrong.matches(&labels));
    assert!(
        !LabelSelector {
            terms: vec![equals("series", "c")]
        }
        .matches(&labels)
    );
    let long = LabelSelector {
        terms: vec![exists(&"k".repeat(LABEL_BYTES_MAX + 1))],
    };
    assert_eq!(long.check(), Err(SelectorProblem::TooLong));
    assert_eq!(
        LabelSelector {
            terms: vec![exists("")]
        }
        .check(),
        Err(SelectorProblem::EmptyKey)
    );
}

// covers: REQ-GOV-017
#[test]
fn copies_wanted_are_the_most_of_matching_rules_the_first_gives_retention_and_protection_wins() {
    let wanted = |count| CopiesWanted {
        level: DomainLevel::Device,
        media: None,
        count,
    };
    let rule = |selector: LabelSelector, count, days: u64, protective| PlacementRule {
        selector,
        target: PlacementTarget {
            copies: vec![wanted(count)],
            retain_for: Some(DurationMs(days * DAY_MS)),
            ..PlacementTarget::default()
        },
        protective,
    };
    let series_b = LabelSelector {
        terms: vec![LabelTerm::Exists {
            key: "series".into(),
        }],
    };
    let policy = Policy {
        rules: vec![
            rule(series_b, 2, 30, false),
            rule(LabelSelector::every(), 4, 90, false),
            rule(LabelSelector::every(), 1, 5, true),
        ],
        approvers_min: 1,
    };
    policy.check().unwrap();
    let read = effective(&policy, &label("series", "b"));
    assert_eq!(read.copies, vec![wanted(4)]);
    assert_eq!(read.retain, Some((0, DurationMs(30 * DAY_MS))));
    assert_eq!(read.protective, Some(2));
    let plain = effective(&policy, &Labels::new());
    assert_eq!(plain.retain, Some((1, DurationMs(90 * DAY_MS))));
    let mut bad = policy.clone();
    bad.rules[2].target.leave = Some(LeavePlace {
        place: place(1),
        not_before: TODAY,
        copies_elsewhere: 1,
    });
    assert_eq!(
        bad.check(),
        Err(PolicyProblem::ProtectiveLeaves { rule: 2 })
    );
    bad.approvers_min = 0;
    assert_eq!(bad.check(), Err(PolicyProblem::NoApprover));
}

// covers: REQ-GOV-004, REQ-GOV-005
#[test]
fn a_hold_by_object_or_by_selector_refuses_authorization() {
    let table = table(&spots());
    let reachable = all_places();
    let mut book = GovernanceBook::default();
    let mut held = record(1, &[1, 2, 3]);
    ended(&mut held);
    let at_end = ask(1, RemovalCause::EndOfRetention, &["keeper-a"]);
    let free = authorize_removal(
        &held,
        &Labels::new(),
        &estate(&table, &book, &reachable),
        &at_end,
    );
    assert_eq!(free.unwrap().places, vec![place(1), place(2), place(3)]);
    govern(
        &mut held,
        GovernanceFact::HoldSet {
            name: HoldName::new("keep").unwrap(),
            scope: HoldScope::Object(object(1)),
            by: person("keeper-b"),
            reason: Reason::new("").unwrap(),
            at: TODAY,
        },
    );
    let refused = authorize_removal(
        &held,
        &Labels::new(),
        &estate(&table, &book, &reachable),
        &at_end,
    );
    assert_eq!(refused, Err(LeftOutReason::Held));
    let mut other = record(2, &[1, 2, 3]);
    ended(&mut other);
    book.apply(&Fact::Governance(Box::new(GovernanceFact::HoldSet {
        name: HoldName::new("series-b").unwrap(),
        scope: HoldScope::Selector(LabelSelector {
            terms: vec![LabelTerm::Equals {
                key: "series".into(),
                value: "b".into(),
            }],
        }),
        by: person("keeper-b"),
        reason: Reason::new("asked").unwrap(),
        at: TODAY,
    })));
    let ask_other = ask(2, RemovalCause::EndOfRetention, &["keeper-a"]);
    let by_selector = authorize_removal(
        &other,
        &label("series", "b"),
        &estate(&table, &book, &reachable),
        &ask_other,
    );
    assert_eq!(by_selector, Err(LeftOutReason::Held));
    let unlabelled = authorize_removal(
        &other,
        &Labels::new(),
        &estate(&table, &book, &reachable),
        &ask_other,
    );
    assert!(unlabelled.is_ok());
}

// covers: REQ-GOV-006
#[test]
fn one_approver_named_twice_counts_once() {
    let table = table(&spots());
    let reachable = all_places();
    let mut book = GovernanceBook::default();
    book.apply(&Fact::Governance(Box::new(GovernanceFact::PolicySet {
        policy: Policy {
            rules: Vec::new(),
            approvers_min: 2,
        },
        by: person("keeper-a"),
        reason: Reason::new("two eyes").unwrap(),
    })));
    let mut item = record(1, &[1, 2, 3]);
    ended(&mut item);
    let estate = estate(&table, &book, &reachable);
    let twice = ask(1, RemovalCause::EndOfRetention, &["keeper-a", "keeper-a"]);
    assert_eq!(
        authorize_removal(&item, &Labels::new(), &estate, &twice),
        Err(LeftOutReason::TooFewApprovers)
    );
    let two = ask(
        1,
        RemovalCause::EndOfRetention,
        &["keeper-b", "keeper-a", "keeper-b"],
    );
    let authorized = authorize_removal(&item, &Labels::new(), &estate, &two).unwrap();
    assert_eq!(
        authorized.approvers,
        vec![person("keeper-a"), person("keeper-b")]
    );
    assert_eq!(distinct_approvers(&two.approvers).len(), 2);
}

// covers: REQ-GOV-007, REQ-GOV-008, REQ-GOV-009
#[test]
fn leaving_needs_copies_elsewhere_on_distinct_devices_one_offline_and_every_copy_reachable() {
    let table = table(&spots());
    let book = GovernanceBook::default();
    let reachable = all_places();
    let leave_1 = ask(1, RemovalCause::LeavePlace(place(1)), &["keeper-a"]);
    // Copies at 1, 2 (site 0), 3 (site 1), 4 (site 2, offline): enough to leave place 1.
    let enough = record(1, &[1, 2, 3, 4]);
    let estate_all = estate(&table, &book, &reachable);
    let left = authorize_removal(&enough, &Labels::new(), &estate_all, &leave_1).unwrap();
    assert_eq!(left.places, vec![place(1)]);
    // No offline copy elsewhere.
    let no_offline = record(1, &[1, 2, 3, 5]);
    assert_eq!(
        authorize_removal(&no_offline, &Labels::new(), &estate_all, &leave_1),
        Err(LeftOutReason::NoOfflineCopyElsewhere)
    );
    // Too few other devices: the floor of guarantee 5 holds whatever the rule says.
    let few = record(1, &[1, 4]);
    assert_eq!(
        authorize_removal(&few, &Labels::new(), &estate_all, &leave_1),
        Err(LeftOutReason::TooFewCopiesElsewhere)
    );
    // A copy not reachable stops it, unless a person decides; the place left must be reachable.
    let some = vec![place(1), place(2), place(4)];
    let estate_some = estate(&table, &book, &some);
    assert_eq!(
        authorize_removal(&enough, &Labels::new(), &estate_some, &leave_1),
        Err(LeftOutReason::CopyUnreachable)
    );
    let mut decided = leave_1.clone();
    decided.unreachable_override = Some(PersonOverride {
        by: person("keeper-c"),
        reason: Reason::new("site 1 is closed").unwrap(),
    });
    let with_three_away = authorize_removal(&enough, &Labels::new(), &estate_some, &decided);
    // The reachable copies at 2 (another device) and 4 (another site, offline) are enough.
    assert_eq!(with_three_away.unwrap().places, vec![place(1)]);
    // An offline-only place is never left automatically.
    let leave_4 = ask(1, RemovalCause::LeavePlace(place(4)), &["keeper-a"]);
    assert_eq!(
        authorize_removal(&enough, &Labels::new(), &estate_all, &leave_4),
        Err(LeftOutReason::OfflineOnlyPlace)
    );
}

// covers: REQ-GOV-002, REQ-GOV-010
#[test]
fn the_planner_counts_removals_and_leaves_out_with_reasons_in_one_closed_list() {
    let table = table(&spots());
    let book = GovernanceBook::default();
    let reachable = all_places();
    let mut records = BTreeMap::new();
    let mut due = record(1, &[1, 2, 4]);
    ended(&mut due);
    records.insert(object(1), due);
    records.insert(object(2), record(2, &[1, 2, 3]));
    let source = Source(records);
    let commands = vec![
        GovernanceCommand::Remove(ask(1, RemovalCause::EndOfRetention, &["keeper-a"])),
        GovernanceCommand::Remove(ask(2, RemovalCause::EndOfRetention, &["keeper-a"])),
        GovernanceCommand::Remove(ask(9, RemovalCause::EndOfRetention, &["keeper-a"])),
    ];
    let estate = estate(&table, &book, &reachable);
    let report = dry_run(&source, &NoLabels, &estate, &commands).unwrap();
    assert_eq!(report.copies_removed, 2);
    assert_eq!(report.bytes_freed, ByteCount(2 * 1_001));
    // The offline copy is left where it is: the object is not removed everywhere.
    assert_eq!(report.objects_removed_everywhere, 0);
    let reasons: Vec<LeftOutReason> = report.left_out.iter().map(|left| left.reason).collect();
    assert_eq!(
        reasons,
        vec![LeftOutReason::NoRetention, LeftOutReason::UnknownObject]
    );
    let planned = plan_governance(&source, &NoLabels, &estate, &commands).unwrap();
    let GovernanceFact::RemovalAuthorized { authorization, .. } = &planned.facts[0] else {
        panic!("not an authorization");
    };
    assert_eq!(
        authorization.left,
        vec![LeftCopy {
            place: place(4),
            reason: LeftReason::OfflineOnly
        }]
    );
    let too_many = vec!["a"; APPROVERS_MAX + 1];
    let crowd = vec![GovernanceCommand::Remove(ask(
        1,
        RemovalCause::EndOfRetention,
        &too_many,
    ))];
    assert_eq!(
        plan_governance(&source, &NoLabels, &estate, &crowd),
        Err(GovernError::TooManyApprovers)
    );
}

// covers: REQ-GOV-018
#[test]
fn governance_facts_read_back_as_written_and_out_of_order_lists_are_refused() {
    let authorization = RemovalAuthorization {
        cause: RemovalCause::LeavePlace(place(2)),
        places: vec![place(2)],
        left: vec![LeftCopy {
            place: place(4),
            reason: LeftReason::OfflineOnly,
        }],
        approvers: vec![person("keeper-a"), person("keeper-b")],
        unreachable_override: None,
        at: TODAY,
        purge_not_before: TODAY,
    };
    let facts = vec![
        GovernanceFact::RetentionSet {
            object: object(3),
            until: TODAY,
            source: RetentionSource::Rule(2),
        },
        GovernanceFact::RemovalAuthorized {
            object: object(3),
            authorization: authorization.clone(),
        },
    ];
    for fact in &facts {
        fact.check().unwrap();
        let mut out = Encoder::new();
        Fact::Governance(Box::new(fact.clone())).encode(&mut out);
        let back: Fact = decode_whole(out.bytes()).unwrap();
        assert_eq!(back, Fact::Governance(Box::new(fact.clone())));
    }
    let mut unordered = authorization;
    unordered.approvers.reverse();
    let fact = GovernanceFact::RemovalAuthorized {
        object: object(3),
        authorization: unordered,
    };
    assert!(fact.check().is_err());
}
