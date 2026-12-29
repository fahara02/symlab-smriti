//! The control API end to end: the server on a temporary socket in front of an invented
//! archive, driven by a plain HTTP client as a host would drive it.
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
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use smriti_api::{Server, object_text, place_text};
use smriti_core::ObjectId;
use support::*;

fn kinds(events: &Value) -> Vec<String> {
    events
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["kind"].as_str().unwrap().to_owned())
        .collect()
}

fn seqs(events: &Value) -> Vec<u64> {
    events
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["seq"].as_u64().unwrap())
        .collect()
}

fn sha256(bytes: &[u8]) -> String {
    object_text(ObjectId(smriti_store::sha256_bytes(bytes)))
}

// covers: REQ-API-005, REQ-API-010, REQ-API-011
#[test]
fn an_offer_shows_in_status_and_in_the_events_after_a_cursor() {
    let work = fresh_folder("offer");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let file = invented_file(&work, "a.bin", b"invented bytes a");
    let offered = client.offer(&file, "offer-a");
    assert_eq!(offered.status, 200, "{:?}", offered.body);
    assert_eq!(offered.body["outcome"], "accepted");
    assert_eq!(offered.body["object"], sha256(b"invented bytes a"));
    assert_eq!(offered.body["labels_kept"], false);
    let status = client.get("/v1/status");
    assert_eq!(status.status, 200);
    assert_eq!(status.body["state"], "running");
    assert_eq!(status.body["counts"]["accepted"], 1);
    assert_eq!(status.body["features"]["offer"], true);
    assert_eq!(status.body["features"]["drill"], false);
    assert!(status.body["protection"]["target"].as_u64().is_some());
    let page = client.events(0);
    assert_eq!(page.status, 200);
    let events = &page.body["events"];
    let numbers = seqs(events);
    assert_eq!(numbers.first(), Some(&1));
    assert!(
        numbers.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "{numbers:?}"
    );
    let found = kinds(events);
    for kind in ["daemon.started", "object.offered", "object.accepted"] {
        assert!(found.contains(&kind.to_owned()), "{found:?}");
    }
    let offered_event = events
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "object.offered")
        .unwrap();
    assert_eq!(offered_event["data"]["idempotency_key"], "offer-a");
    assert_eq!(offered_event["data"]["person"], "tester");
    let cursor = page.body["last_seq"].as_u64().unwrap();
    let empty = client.get(&format!("/v1/events?after={cursor}&wait_ms=100"));
    assert_eq!(empty.body["events"], json!([]));
    let later = invented_file(&work, "b.bin", b"invented bytes b");
    let sender = Client {
        listening: client.listening.clone(),
        token: TOKEN.to_owned(),
    };
    let offering = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        sender.offer(&later, "offer-b").status
    });
    let waited = client.get(&format!("/v1/events?after={cursor}&wait_ms=20000"));
    assert_eq!(seqs(&waited.body["events"]).first(), Some(&(cursor + 1)));
    assert_eq!(offering.join().unwrap(), 200);
    let query = client.post(
        "/v1/query",
        "unused",
        json!({ "objects": [sha256(b"invented bytes a")] }),
    );
    assert_eq!(query.status, 200, "{:?}", query.body);
    let record = &query.body["records"][0];
    assert_eq!(record["found"], true);
    assert!(record["valid_copies"].as_u64().unwrap() >= 1);
    assert!(
        record["copies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|copy| copy["counts"] == true)
    );
    server.stop();
}

// covers: REQ-API-012, REQ-API-007
#[test]
fn a_restart_goes_on_from_the_cursor_and_keeps_answers() {
    let work = fresh_folder("restart");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let first = invented_file(&work, "a.bin", b"first invented file");
    let answer = client.offer(&first, "restart-a");
    assert_eq!(answer.status, 200);
    let before = client.events(0).body;
    let cursor = before["last_seq"].as_u64().unwrap();
    let stream = before["stream"].clone();
    server.stop();

    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let second = invented_file(&work, "b.bin", b"second invented file");
    assert_eq!(client.offer(&second, "restart-b").status, 200);
    let after = client.events(cursor).body;
    assert_eq!(after["stream"], stream);
    let numbers = seqs(&after["events"]);
    assert_eq!(numbers.first(), Some(&(cursor + 1)), "{after:?}");
    assert!(kinds(&after["events"]).contains(&"daemon.started".to_owned()));
    let again = client.offer(&first, "restart-a");
    assert_eq!(again.status, 200);
    assert!(again.replay);
    assert_eq!(again.body, answer.body);
    let other = client.post(
        "/v1/offer",
        "restart-a",
        json!({ "path": second.display().to_string() }),
    );
    assert_eq!(other.status, 422);
    assert_eq!(code(&other), "idempotency_key_reused");
    let missing = client.send("POST", "/v1/offer", None, Some(&json!({ "path": "/x" })));
    assert_eq!(code(&missing), "idempotency_key_missing");
    server.stop();
}

// covers: REQ-API-004
#[test]
fn a_wrong_or_missing_token_is_refused() {
    let work = fresh_folder("token");
    let server = Server::start(config(&work)).unwrap();
    let mut client = Client::new(&server);
    client.token = "invented-token-0123456789abcdef012345678X".to_owned();
    let answer = client.get("/v1/status");
    assert_eq!(answer.status, 401);
    assert_eq!(code(&answer), "unauthorized");
    client.token = String::new();
    assert_eq!(client.get("/v1/status").status, 401);
    client.token = TOKEN.to_owned();
    assert_eq!(client.get("/v1/status").status, 200);
    server.stop();
}

// covers: REQ-API-013
#[test]
fn a_cursor_outside_the_kept_window_is_a_typed_error() {
    let work = fresh_folder("window");
    let mut config = config(&work);
    config.events_kept = 3;
    let server = Server::start(config).unwrap();
    let client = Client::new(&server);
    for n in 0..3 {
        let file = invented_file(
            &work,
            &format!("{n}.bin"),
            format!("window file {n}").as_bytes(),
        );
        assert_eq!(client.offer(&file, &format!("window-{n}")).status, 200);
    }
    thread::sleep(Duration::from_millis(600));
    let old = client.events(0);
    assert_eq!(old.status, 410, "{:?}", old.body);
    assert_eq!(code(&old), "cursor_too_old");
    assert_eq!(old.body["error"]["details"]["reason"], "older");
    assert!(old.body["events"].is_null());
    let last = old.body["error"]["details"]["last_seq"].as_u64().unwrap();
    let oldest = old.body["error"]["details"]["oldest_seq"].as_u64().unwrap();
    let ahead = client.events(last + 1_000);
    assert_eq!(ahead.status, 410);
    assert_eq!(ahead.body["error"]["details"]["reason"], "ahead");
    let kept = client.events(oldest - 1);
    assert_eq!(kept.status, 200);
    assert_eq!(seqs(&kept.body["events"]).len(), 3);
    server.stop();
}

// covers: REQ-API-015, REQ-API-016
#[test]
fn a_fetch_with_one_file_refused_ends_partly_failed_with_per_file_results() {
    let work = fresh_folder("fetch");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let bytes = b"invented bytes to fetch back";
    let file = invented_file(&work, "keep.bin", bytes);
    assert_eq!(client.offer(&file, "fetch-offer").status, 200);
    let sent_to = work.join("out").join("back.bin");
    let refused_to = work.join("out").join("never.bin");
    let unknown = "00".repeat(32);
    let items = json!([
        { "object": sha256(bytes), "destination": sent_to.display().to_string() },
        { "object": unknown, "destination": refused_to.display().to_string() },
    ]);
    let queued = client.post("/v1/fetch", "fetch-1", json!({ "items": items }));
    assert_eq!(queued.status, 200, "{:?}", queued.body);
    assert_eq!(queued.body["kind"], "fetch");
    let job = client.final_job(queued.body["job"].as_u64().unwrap());
    assert_eq!(job["state"], "partly_failed", "{job:?}");
    assert_eq!(job["items"][0]["result"], "sent");
    assert_eq!(job["items"][1]["result"], "refused");
    assert_eq!(job["items"][1]["reason"], "unknown_object");
    assert_eq!(
        job["counts"],
        json!({ "sent": 1, "refused": 1, "failed": 0 })
    );
    assert_eq!(job["progress"]["done"], 2);
    assert_eq!(job["progress"]["total"], 2);
    assert_eq!(job["progress"]["bytes_done"], bytes.len());
    assert_eq!(job["resumed_after_restart"], false);
    assert_eq!(fs::read(&sent_to).unwrap(), bytes);
    assert!(!refused_to.exists());
    let again = client.post(
        "/v1/fetch",
        "fetch-2",
        json!({ "items": [items[0].clone()] }),
    );
    let job = client.final_job(again.body["job"].as_u64().unwrap());
    assert_eq!(
        job["state"], "done",
        "an exact copy at the destination counts as sent"
    );
    let elsewhere = work.join("elsewhere").display().to_string();
    let outside = json!([{ "object": sha256(bytes), "destination": elsewhere }]);
    let refused = client.post("/v1/fetch", "fetch-3", json!({ "items": outside }));
    let job = client.final_job(refused.body["job"].as_u64().unwrap());
    assert_eq!(job["state"], "failed");
    assert_eq!(job["items"][0]["reason"], "path_not_allowed");
    let events = client.events(0).body;
    assert!(kinds(&events["events"]).contains(&"job.finished".to_owned()));
    let finished = client.post("/v1/jobs/cancel", "cancel-1", json!({ "job": 1 }));
    assert_eq!(code(&finished), "job_finished");
    server.stop();
}

// covers: REQ-API-008, REQ-API-006
#[test]
fn reserved_endpoints_and_paths_outside_the_roots_answer_typed_errors() {
    let work = fresh_folder("reserved");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let drill = client.post("/v1/drill", "drill-1", json!({}));
    assert_eq!(drill.status, 501);
    assert_eq!(code(&drill), "not_built");
    assert_eq!(drill.body["error"]["details"]["feature"], "drill");
    assert_eq!(code(&client.get("/v1/health")), "not_built");
    assert_eq!(
        client.get("/v1/objects?label=a:b").status,
        200,
        "a label query is answered"
    );
    assert_eq!(code(&client.get("/v1/nothing")), "not_found");
    assert_eq!(code(&client.get("/v1/offer")), "method_not_allowed");
    let outside = work.join("outside.bin");
    fs::write(&outside, b"outside").unwrap();
    let answer = client.offer(&outside, "outside-1");
    assert_eq!(answer.status, 403);
    assert_eq!(code(&answer), "path_not_allowed");
    let relative = client.post("/v1/offer", "relative-1", json!({ "path": "in/a.bin" }));
    assert_eq!(code(&relative), "path_invalid");
    server.stop();
}

// covers: REQ-API-017
#[test]
fn a_paused_daemon_refuses_changes_until_resumed() {
    let work = fresh_folder("pause");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let paused = client.post(
        "/v1/pause",
        "pause-1",
        json!({ "person": "tester", "reason": "test" }),
    );
    assert_eq!(paused.body["state"], "paused");
    assert_eq!(client.get("/v1/status").body["state"], "paused");
    let file = invented_file(&work, "p.bin", b"paused file");
    let refused = client.offer(&file, "pause-offer");
    assert_eq!(refused.status, 409);
    assert_eq!(code(&refused), "paused");
    let resumed = client.post("/v1/resume", "resume-1", json!({ "reason": "test" }));
    assert_eq!(resumed.body["state"], "running");
    let offered = client.offer(&file, "pause-offer");
    assert_eq!(
        offered.status, 200,
        "a paused answer is not kept: {:?}",
        offered.body
    );
    assert!(!offered.replay);
    server.stop();
}

// covers: REQ-API-018, REQ-API-019, REQ-API-020
#[test]
fn holds_places_and_approvals_are_taken_and_shown() {
    let work = fresh_folder("decide");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let file = invented_file(&work, "h.bin", b"held file");
    let object = client.offer(&file, "hold-offer").body["object"]
        .as_str()
        .unwrap()
        .to_owned();
    let hold =
        json!({ "object": object, "person": "tester", "reason": "review", "kind": "review" });
    let held = client.post("/v1/holds/set", "hold-1", hold);
    assert_eq!(held.status, 200, "{:?}", held.body);
    let number = held.body["hold"].as_u64().unwrap();
    let listed = client.get("/v1/holds");
    assert_eq!(listed.body["holds"][0]["hold"], number);
    let record = client
        .post("/v1/query", "q", json!({ "objects": [object] }))
        .body;
    assert_eq!(record["records"][0]["held"], true);
    let held_list = client.get("/v1/objects?state=held").body;
    assert_eq!(held_list["objects"], json!([object]));
    let release = json!({ "hold": number, "person": "tester", "reason": "done" });
    assert_eq!(
        client
            .post("/v1/holds/release", "release-1", release)
            .status,
        200
    );
    let record = client
        .post("/v1/query", "q", json!({ "objects": [object] }))
        .body;
    assert_eq!(record["records"][0]["held"], false);
    let place_two = place_text(place(2));
    let detached = client.post(
        "/v1/places/detach",
        "detach-1",
        json!({ "place": place_two }),
    );
    assert_eq!(detached.body["attached"], false);
    let places = client.get("/v1/places").body;
    assert_eq!(places["places"][1]["attached"], false);
    assert_eq!(places["places"][0]["site"], 101);
    assert!(places["places"][0]["used_bytes"].is_null());
    let attached = client.post(
        "/v1/places/attach",
        "attach-1",
        json!({ "place": place_two }),
    );
    assert_eq!(attached.body["attached"], true);
    let unknown = place_text(place(9));
    let approval = json!({ "object": object, "place": unknown, "approvers": ["a"], "reason": "r" });
    assert_eq!(
        code(&client.post("/v1/removals/approve", "approve-1", approval)),
        "unknown_place"
    );
    let place_one = place_text(place(1));
    let approval =
        json!({ "object": object, "place": place_one, "approvers": ["a"], "reason": "r" });
    let approved = client.post("/v1/removals/approve", "approve-2", approval);
    assert_eq!(approved.status, 200, "{:?}", approved.body);
    assert_eq!(approved.body["approved"], true);
    server.stop();
}

// covers: REQ-API-021
#[test]
fn object_lists_are_paged_in_a_stated_order() {
    let work = fresh_folder("lists");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let mut ids = Vec::new();
    for n in 0..3 {
        let file = invented_file(
            &work,
            &format!("{n}.bin"),
            format!("listed file {n}").as_bytes(),
        );
        ids.push(
            client.offer(&file, &format!("list-{n}")).body["object"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    ids.sort();
    let first = client.get("/v1/objects?limit=2").body;
    assert_eq!(first["objects"], json!([ids[0], ids[1]]));
    let next = first["next"].as_str().unwrap().to_owned();
    let second = client
        .get(&format!("/v1/objects?limit=2&after={next}"))
        .body;
    assert_eq!(second["objects"], json!([ids[2]]));
    assert!(second["next"].is_null());
    let oldest = client.get("/v1/objects?state=oldest_check&limit=10").body;
    assert_eq!(oldest["objects"].as_array().unwrap().len(), 3);
    assert_eq!(
        code(&client.get("/v1/objects?after=garbage")),
        "bad_request"
    );
    server.stop();
}

// covers: REQ-API-024
#[test]
fn media_volumes_and_corrections_are_taken_through_the_api() {
    let work = fresh_folder("media");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let status = client.get("/v1/status").body;
    for feature in ["media", "volumes", "corrections"] {
        assert_eq!(status["features"][feature], true, "{feature}");
    }
    // A place's medium: changed once, the same again is no change.
    let place_one = place_text(place(1));
    let describe = json!({ "place": place_one, "media_kind": "spinning_disk", "offline": false });
    let first = client.post("/v1/places/describe", "describe-1", describe.clone());
    assert_eq!(first.status, 200, "{:?}", first.body);
    assert_eq!(first.body["changed"], true);
    let again = client.post("/v1/places/describe", "describe-2", describe);
    assert_eq!(again.body["changed"], false);
    let unknown_kind = json!({ "place": place_one, "media_kind": "floppy", "offline": false });
    assert_eq!(
        code(&client.post("/v1/places/describe", "describe-3", unknown_kind)),
        "bad_request"
    );
    // Disks that form one device: an unknown arrangement is a field error, and disks of two
    // sites are refused by the archive, typed.
    let striped_nonsense = json!({ "group": 900, "disks": [201, 202], "arrangement": "woven" });
    assert_eq!(
        code(&client.post("/v1/devices/group", "group-1", striped_nonsense)),
        "bad_request"
    );
    let two_sites = json!({ "group": 201, "disks": [202], "arrangement": "striped" });
    let refused = client.post("/v1/devices/group", "group-2", two_sites);
    assert!(
        (400..500).contains(&refused.status),
        "two sites are refused: {:?}",
        refused.body
    );
    // A folder with no volume label is not recognised and not attached; a folder place is
    // not a volume to detach.
    let blank = work.join("blank-volume");
    std::fs::create_dir_all(&blank).unwrap();
    let path = blank.to_str().unwrap();
    let attached = client.post("/v1/volumes/attach", "volume-1", json!({ "path": path }));
    assert_eq!(attached.status, 200, "{:?}", attached.body);
    assert_eq!(attached.body["recognized"], false);
    assert_eq!(attached.body["attached"], false);
    assert_eq!(
        code(&client.post("/v1/volumes/attach", "volume-2", json!({ "path": "rel/x" }))),
        "bad_request"
    );
    let not_a_volume = client.post(
        "/v1/volumes/detach",
        "volume-3",
        json!({ "place": place_one }),
    );
    assert!(
        (400..500).contains(&not_a_volume.status),
        "{:?}",
        not_a_volume.body
    );
    // One object supersedes another; an unknown object is a typed error.
    let a = invented_file(&work, "a.bin", b"first version");
    let b = invented_file(&work, "b.bin", b"second version");
    let a = client.offer(&a, "offer-a").body["object"]
        .as_str()
        .unwrap()
        .to_owned();
    let b = client.offer(&b, "offer-b").body["object"]
        .as_str()
        .unwrap()
        .to_owned();
    let correction = json!({ "retired": a, "by": b, "person": "tester", "reason": "newer" });
    let corrected = client.post("/v1/corrections", "correct-1", correction);
    assert_eq!(corrected.status, 200, "{:?}", corrected.body);
    assert_eq!(corrected.body["retired"], a);
    let missing = "00".repeat(32);
    let unknown = json!({ "retired": missing, "by": b, "person": "tester", "reason": "x" });
    assert_eq!(
        code(&client.post("/v1/corrections", "correct-2", unknown)),
        "unknown_object"
    );
    let kinds = kinds(&client.events(0).body["events"]);
    for kind in ["place.described", "object.corrected"] {
        assert!(kinds.iter().any(|seen| seen == kind), "{kind} in {kinds:?}");
    }
    server.stop();
}

// covers: REQ-API-025
#[test]
fn bytes_uploaded_in_the_request_are_kept_and_their_answer_is_the_receipt() {
    let work = fresh_folder("upload");
    let server = Server::start(config(&work)).unwrap();
    let client = Client::new(&server);
    let bytes = b"invented sound of part four".to_vec();
    let digest = sha256(&bytes);
    let labels = r#"{"dictation":"d-1","part":"4"}"#;
    let answer = client.upload(
        &bytes,
        "upload-1",
        &[("Smriti-Sha256", &digest), ("Smriti-Labels", labels)],
    );
    assert_eq!(answer.status, 200, "{:?}", answer.body);
    assert_eq!(answer.body["outcome"], "accepted");
    assert_eq!(answer.body["labels_kept"], true);
    assert_eq!(answer.body["object"].as_str(), Some(digest.as_str()));
    let intake = work.join("home").join("intake");
    let waiting = std::fs::read_dir(&intake)
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(waiting, 0, "the waiting copy goes once answered");
    // Found again by its label, for playback.
    let found = client.get("/v1/objects?label=dictation:d-1");
    assert_eq!(found.status, 200, "{:?}", found.body);
    assert_eq!(found.body["objects"], json!([digest.clone()]));
    let none = client.get("/v1/objects?label=dictation:d-2");
    assert_eq!(none.body["objects"], json!([]));
    // Sent again with the same key: the same answer, replayed.
    let again = client.upload(
        &bytes,
        "upload-1",
        &[("Smriti-Sha256", &digest), ("Smriti-Labels", labels)],
    );
    assert!(again.replay);
    assert_eq!(again.body, answer.body);
    // The same bytes under a new key: already kept.
    let twice = client.upload(&bytes, "upload-2", &[]);
    assert_eq!(twice.body["outcome"], "already_accepted");
    // Bytes that are not the hash given are refused, and nothing waits.
    let wrong = client.upload(b"other bytes", "upload-3", &[("Smriti-Sha256", &digest)]);
    assert_eq!(wrong.status, 422);
    assert_eq!(code(&wrong), "digest_mismatch");
    server.stop();
}

// covers: REQ-API-026
#[test]
fn an_offer_with_a_retention_rules_label_is_kept_for_its_days() {
    let work = fresh_folder("retain");
    let mut settings = config(&work);
    settings.retention_rules = vec![smriti_api::RetentionRule {
        key: "kind".to_owned(),
        value: "voice".to_owned(),
        days: 90,
    }];
    let server = Server::start(settings).unwrap();
    let client = Client::new(&server);
    let kept = client.upload(
        b"invented voice part",
        "retain-1",
        &[("Smriti-Labels", r#"{"kind":"voice"}"#)],
    );
    assert_eq!(kept.body["outcome"], "accepted", "{:?}", kept.body);
    let other = client.upload(
        b"invented other part",
        "retain-2",
        &[("Smriti-Labels", r#"{"kind":"note"}"#)],
    );
    assert_eq!(other.body["outcome"], "accepted");
    let events = client.events(0).body;
    let set: Vec<&Value> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["kind"] == "retention.set")
        .collect();
    assert_eq!(
        set.len(),
        1,
        "only the rule's label is retained: {events:?}"
    );
    server.stop();
}
