//! Conflicts of the journals through the control API: a real disagreement made by editing one
//! place's copy of a record, then listed, previewed and resolved, and resolved again.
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

use serde_json::json;
use smriti_api::Server;
use smriti_core::{SealedRecord, TimeMs};
use smriti_engine::{JOURNAL_FOLDER, Sha256Chain};
use support::*;

/// The journal's record files below a place folder, sorted.
fn records(place_root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![place_root.join(JOURNAL_FOLDER)];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rec") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Reseals the record at `path` with a moment one millisecond later: the same facts, another
/// reading.
fn edit(path: &Path) {
    let mut sealed = SealedRecord::from_bytes(&fs::read(path).unwrap(), &Sha256Chain).unwrap();
    sealed.record.at = TimeMs(sealed.record.at.0 + 1);
    fs::write(
        path,
        SealedRecord::seal(sealed.record, &Sha256Chain).to_bytes(),
    )
    .unwrap();
}

// covers: REQ-API-022
#[test]
fn a_conflict_is_listed_previewed_and_resolved_once() {
    let work = fresh_folder("conflict");
    let config = config(&work);
    let server = Server::start(config.clone()).unwrap();
    let client = Client::new(&server);
    for n in 0..3 {
        let file = invented_file(
            &work,
            &format!("{n}.bin"),
            format!("conflict file {n}").as_bytes(),
        );
        assert_eq!(client.offer(&file, &format!("conflict-{n}")).status, 200);
    }
    server.stop();
    let files = records(&config.engine.places[0].root);
    assert!(files.len() >= 3, "{files:?}");
    edit(&files[1]);

    let server = Server::start(config.clone()).unwrap();
    let client = Client::new(&server);
    let status = client.get("/v1/status");
    assert_eq!(status.body["state"], "stopped", "{:?}", status.body);
    assert_eq!(status.body["features"]["conflicts"], true);
    let file = invented_file(&work, "late.bin", b"offered while stopped");
    assert_eq!(code(&client.offer(&file, "late")), "stopped_for_person");
    let listed = client.get("/v1/conflicts");
    assert_eq!(listed.status, 200, "{:?}", listed.body);
    let conflicts = listed.body["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    let conflict = &conflicts[0];
    let id = conflict["id"].as_str().unwrap().to_owned();
    assert!(id.starts_with('c') && id.len() == 13, "{id}");
    assert_eq!(conflict["kind"], "observations_differ");
    assert_eq!(conflict["blocks_opening"], true);
    assert_eq!(
        conflict["choices"],
        json!(["keep_reading", "resume_as_new_writer", "defer"])
    );
    assert_eq!(conflict["readings"].as_array().unwrap().len(), 2);
    assert!(conflict["decision"].is_null());
    let recommended = conflict["recommended"].clone();
    assert_eq!(recommended["kind"], "keep_reading");

    let shown = client.post(
        "/v1/conflicts/preview",
        "unused",
        json!({ "conflict": id, "choice": recommended }),
    );
    assert_eq!(shown.status, 200, "{:?}", shown.body);
    assert_eq!(shown.body["chain_follows"], true);
    assert_eq!(
        client.get("/v1/status").body["state"],
        "stopped",
        "a preview writes nothing"
    );

    let unfit = json!({ "conflict": id, "choice": { "kind": "keep_both" }, "person": "keeper",
        "reason": "try" });
    let refused = client.post("/v1/conflicts/resolve", "resolve-unfit", unfit);
    assert_eq!(code(&refused), "conflict_choice_not_allowed");
    assert_eq!(
        refused.body["error"]["details"]["allowed"],
        json!(["keep_reading", "resume_as_new_writer", "defer"])
    );
    let unknown = json!({ "conflict": "c000000000000", "choice": recommended, "person": "keeper",
        "reason": "try" });
    let unknown = client.post("/v1/conflicts/resolve", "resolve-unknown", unknown);
    assert_eq!(code(&unknown), "no_such_conflict");
    assert_eq!(unknown.body["error"]["details"]["open"], json!([id]));

    let choice = json!({ "conflict": id, "choice": recommended, "person": "keeper",
        "reason": "the next record follows this reading" });
    let done = client.post("/v1/conflicts/resolve", "resolve-1", choice.clone());
    assert_eq!(done.status, 200, "{:?}", done.body);
    assert_eq!(done.body["already"], false);
    assert_eq!(done.body["decision"]["person"], "keeper");
    assert_eq!(
        client.get("/v1/status").body["state"],
        "running",
        "opened again"
    );
    let again = client.post("/v1/conflicts/resolve", "resolve-2", choice);
    assert_eq!(again.status, 200, "{:?}", again.body);
    assert_eq!(again.body["already"], true);
    assert_eq!(client.get("/v1/conflicts").body["conflicts"], json!([]));
    assert_eq!(client.offer(&file, "late-again").status, 200);
    let events = client.events(0).body;
    let resolved = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "conflict.resolved")
        .count();
    assert_eq!(resolved, 2);
    server.stop();
}
