//! Configuration through the control API: read with defaults and ranges, changed live as a
//! whole or not at all, kept across a restart.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

mod support;

use serde_json::{Value, json};
use smriti_api::Server;
use support::*;

fn setting(config: &Value, key: &str) -> Value {
    config["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["key"] == key)
        .cloned()
        .unwrap()
}

fn patch(client: &Client, key: &str, settings: Value) -> Answer {
    let body = json!({ "settings": settings, "person": "keeper", "reason": "test" });
    client.send("PATCH", "/v1/config", Some(key), Some(&body))
}

// covers: REQ-API-023
#[test]
fn settings_are_read_changed_live_as_a_whole_and_kept() {
    let work = fresh_folder("config");
    let config = config(&work);
    let server = Server::start(config.clone()).unwrap();
    let client = Client::new(&server);
    let read = client.get("/v1/config");
    assert_eq!(read.status, 200, "{:?}", read.body);
    let target = setting(&read.body, "copies_target");
    assert_eq!(target["value"], 3);
    assert_eq!(target["default"], 3);
    assert_eq!(target["live"], true);
    assert_eq!(target["source"], "default");
    assert!(target["max"].as_u64().unwrap() >= 3);

    let wrong = patch(
        &client,
        "wrong",
        json!({ "copies_target": 0, "no_such_key": 1, "hold_ms": "x" }),
    );
    assert_eq!(wrong.status, 400, "{:?}", wrong.body);
    assert_eq!(code(&wrong), "config_invalid");
    let problems = wrong.body["error"]["details"]["problems"]
        .as_array()
        .unwrap()
        .clone();
    let kinds: Vec<&str> = problems
        .iter()
        .map(|p| p["problem"].as_str().unwrap())
        .collect();
    for kind in ["out_of_range", "unknown_key", "wrong_type"] {
        assert!(kinds.contains(&kind), "{problems:?}");
    }
    assert_eq!(
        setting(&client.get("/v1/config").body, "copies_target")["value"],
        3,
        "nothing changed"
    );
    let mismatch = patch(&client, "mismatch", json!({ "hold_ms": 30_000 }));
    assert_eq!(code(&mismatch), "config_invalid");
    let place_key = patch(&client, "place", json!({ "place.x.can_hold": false }));
    assert_eq!(
        place_key.body["error"]["details"]["problems"][0]["problem"],
        "not_live"
    );

    let changed = patch(&client, "change-1", json!({ "copies_target": 2 }));
    assert_eq!(changed.status, 200, "{:?}", changed.body);
    assert_eq!(
        changed.body["changed"],
        json!([{ "key": "copies_target", "old": 3, "new": 2 }])
    );
    let status = client.get("/v1/status").body;
    assert_eq!(status["state"], "running");
    assert_eq!(
        status["protection"]["target"], 2,
        "in force without a restart"
    );
    let same = patch(&client, "change-2", json!({ "copies_target": 2 }));
    assert_eq!(same.body["changed"], json!([]));
    let events = client.events(0).body;
    let change = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["kind"] == "config.changed")
        .cloned()
        .unwrap();
    assert_eq!(change["data"]["person"], "keeper");
    assert_eq!(change["data"]["idempotency_key"], "change-1");
    server.stop();

    let server = Server::start(config).unwrap();
    let client = Client::new(&server);
    let target = setting(&client.get("/v1/config").body, "copies_target");
    assert_eq!(target["value"], 2, "kept across a restart");
    assert_eq!(target["source"], "changed");
    server.stop();
}
