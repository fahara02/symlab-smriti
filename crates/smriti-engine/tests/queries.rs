//! Labels and queries on real folder places: labels set at the offer and changed later, kept in
//! the journal with their history and rebuilt from the files; counts by label and protection,
//! the objects a lost site would take, the objects below target, the oldest check by label.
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
use std::ops::ControlFlow;

use smriti_core::{DomainId, Label, LabelChange, LabelProblem, ObjectId, RecordNo};
use smriti_engine::{
    BelowRow, Engine, EngineError, LabelRow, LossRow, Offer, OldestRow, Protection, QueryError,
    SystemHostClock, label_history, rebuild_index,
};
use smriti_layout::adopted::{self, Found};
use smriti_layout::generator::{InventedChecker, invented_config};
use support::*;

fn label(key: &str, value: &str) -> Label {
    Label {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

fn set(object: ObjectId, labels: Vec<Label>) -> LabelChange {
    LabelChange {
        object,
        set: labels,
        unset: Vec::new(),
    }
}

fn label_rows(engine: &Engine, key: &str) -> Vec<LabelRow> {
    let mut rows = Vec::new();
    engine
        .status_by_label(key, &mut |row| {
            rows.push(row.clone());
            ControlFlow::Continue(())
        })
        .unwrap();
    rows
}

fn loss_rows(engine: &Engine, node: u32) -> Vec<LossRow> {
    let mut rows = Vec::new();
    engine
        .lost_if(DomainId(node), &mut |row| {
            rows.push(*row);
            ControlFlow::Continue(())
        })
        .unwrap();
    rows
}

/// The offers of every data file of the invented tree at `root`.
fn offers(root: &std::path::Path) -> Vec<Offer> {
    let mut found = Vec::new();
    adopted::adopt(
        root,
        &invented_config(),
        Some(&InventedChecker),
        &mut |item| {
            if let Found::Object(entry) = item {
                found.push(Offer::from_adopted(root, &entry));
            }
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    found
}

// covers: REQ-LABEL-003, REQ-QUERY-001, REQ-QUERY-002, REQ-QUERY-003, REQ-QUERY-004
#[test]
fn labels_are_kept_and_queries_group_and_simulate_by_them() {
    let work = fresh_folder("queries");
    let (root, _) = tree(&work, "tree", plain(29, 12));
    let config = three_places(&work);
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    for (n, offer) in offers(&root).into_iter().enumerate() {
        let value = if n % 2 == 0 { "north" } else { "south" };
        engine
            .offer_labelled(offer, vec![label("collection", value)])
            .unwrap();
    }
    engine.run_until_idle().unwrap();
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    assert_eq!(objects.len(), 12);

    // Counts and bytes by value and protection, in a fixed order.
    let rows = label_rows(&engine, "collection");
    let summary: Vec<(Option<&str>, Protection, u64)> = rows
        .iter()
        .map(|row| (row.value.as_deref(), row.protection, row.objects))
        .collect();
    assert_eq!(
        summary,
        vec![
            (Some("north"), Protection::Protected, 6),
            (Some("south"), Protection::Protected, 6)
        ]
    );
    assert!(rows.iter().all(|row| row.bytes > 0));
    assert_eq!(
        label_rows(&engine, "collection"),
        rows,
        "the same rows again"
    );
    let unlabelled = label_rows(&engine, "year");
    assert_eq!(unlabelled.len(), 1);
    assert_eq!(
        (unlabelled[0].value.clone(), unlabelled[0].objects),
        (None, 12)
    );

    // An object kept only at site 1, while place 3 is away.
    engine.set_away(place(3)).unwrap();
    let (more, _) = tree(&work, "more", plain(31, 1));
    let extra = offers(&more).remove(0);
    let extra_id = extra.object();
    engine
        .offer_labelled(
            extra,
            vec![label("collection", "east"), label("year", "2026")],
        )
        .unwrap();
    engine.run_until_idle().unwrap();
    assert_eq!(
        loss_rows(&engine, 101)
            .iter()
            .map(|row| row.object)
            .collect::<Vec<_>>(),
        vec![extra_id]
    );
    let lost = loss_rows(&engine, 101)[0];
    assert_eq!((lost.valid_now, lost.valid_after), (2, 0));
    assert!(
        loss_rows(&engine, 201).is_empty(),
        "one device lost leaves one copy"
    );
    assert!(loss_rows(&engine, 102).is_empty());

    // Below target, by label.
    let mut below: Vec<BelowRow> = Vec::new();
    let filter = label("collection", "east");
    engine
        .below_target(Some(&filter), &mut |row| {
            below.push(*row);
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(below.len(), 1);
    assert_eq!(
        (below[0].object, below[0].valid, below[0].protection),
        (extra_id, 2, Protection::BelowTarget)
    );
    let mut none = 0;
    let filter = label("collection", "north");
    engine
        .below_target(Some(&filter), &mut |_| {
            none += 1;
            ControlFlow::Continue(())
        })
        .unwrap();
    assert_eq!(none, 0);

    // The oldest check by value: one row per value, in value order.
    let mut oldest: Vec<OldestRow> = Vec::new();
    engine
        .oldest_check_by_label("collection", &mut |row| {
            oldest.push(row.clone());
            ControlFlow::Continue(())
        })
        .unwrap();
    let values: Vec<Option<&str>> = oldest.iter().map(|row| row.value.as_deref()).collect();
    assert_eq!(values, vec![Some("east"), Some("north"), Some("south")]);
    assert_eq!(oldest[0].object, extra_id);

    // Typed errors, a visitor that stops, and the bound on groups.
    assert_eq!(
        engine.lost_if(DomainId(999), &mut |_| ControlFlow::Continue(())),
        Err(QueryError::UnknownNode(DomainId(999)))
    );
    assert_eq!(
        engine.status_by_label("Bad Key", &mut |_| ControlFlow::Continue(())),
        Err(QueryError::Key(LabelProblem::KeyCharacters))
    );
    let mut seen = 0;
    engine
        .status_by_label("collection", &mut |_| {
            seen += 1;
            ControlFlow::Break(())
        })
        .unwrap();
    assert_eq!(seen, 1);
    let rule = engine.query_rule();
    assert_eq!(
        engine
            .index()
            .status_by_label("collection", (rule, 2), &mut |_| ControlFlow::Continue(())),
        Err(QueryError::TooManyGroups { max: 2 })
    );

    // Labels change later, journaled, within their bound; the history is in the files.
    let first = objects[0];
    let change = LabelChange {
        object: first,
        set: vec![label("collection", "west")],
        unset: Vec::new(),
    };
    engine.relabel(change).unwrap();
    assert_eq!(engine.labels(first), [label("collection", "west")]);
    let many: Vec<Label> = (0..31).map(|n| label(&format!("k{n:02}"), "v")).collect();
    engine.relabel(set(first, many)).unwrap();
    assert_eq!(engine.labels(first).len(), 32);
    assert!(matches!(
        engine.relabel(set(first, vec![label("zz", "v")])),
        Err(EngineError::Labels(LabelProblem::TooMany))
    ));
    assert!(matches!(
        engine.offer_labelled(offers(&more).remove(0), vec![label("", "v")]),
        Err(EngineError::Labels(LabelProblem::KeyLength))
    ));
    // Offered again with a label that would not fit once merged: refused before the offer.
    let again = offers(&root)
        .into_iter()
        .find(|offer| offer.object() == first)
        .unwrap();
    let already = engine.report().already_accepted;
    assert!(matches!(
        engine.offer_labelled(again, vec![label("zz", "v")]),
        Err(EngineError::Labels(LabelProblem::TooMany))
    ));
    assert_eq!(
        engine.report().already_accepted,
        already,
        "nothing was offered"
    );
    assert_eq!(engine.labels(first).len(), 32);
    engine.attach(place(3)).unwrap();
    engine.run_until_idle().unwrap();
    let live = engine.index().bytes();
    engine.close().unwrap();
    let rebuilt = rebuild_index(&config.places, &config.settings).unwrap();
    assert_eq!(rebuilt.bytes(), live, "labels rebuilt from the files");
    assert_eq!(rebuilt.labels(first).len(), 32);
    let mut history: Vec<(RecordNo, LabelChange)> = Vec::new();
    label_history(
        &config.places,
        &config.settings,
        first,
        &mut |number, change| {
            history.push((number, change.clone()));
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    let values: Vec<&str> = history
        .iter()
        .filter_map(|(_, change)| change.set.first().map(|label| label.value.as_str()))
        .collect();
    assert_eq!(values.len(), 3, "{history:?}");
    assert!(matches!(values[0], "north" | "south"));
    assert_eq!(values[1..], ["west", "v"]);
    assert!(history.windows(2).all(|pair| pair[0].0 <= pair[1].0));
    fs::remove_dir_all(&work).unwrap();
}
