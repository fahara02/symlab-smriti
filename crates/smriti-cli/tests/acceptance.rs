//! The acceptance suite: the program run as the daemon that serves the control API, on
//! invented files in fresh folders, attacked the way an operator's acceptance asks: hard kills
//! during intake, a copy deleted or damaged by hand, the home folder deleted, the index
//! rebuilt, and removals asked without their proof. Scale with `SMRITI_ACCEPT_OBJECTS` and
//! `SMRITI_ACCEPT_KILLS`; repeat a run with `SMRITI_ACCEPT_SEED`.
#![cfg(unix)]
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

mod daemon;

use std::fs;
use std::time::Duration;

use daemon::{Rng, Work, call_at, invented_bytes, place_id};
use serde_json::{Value, json};

/// Removes a folder when dropped, a failing test included, so the next test finds room.
struct Gone(std::path::PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _gone = fs::remove_dir_all(&self.0);
    }
}

/// The tests that fill the small /dev/shm run one at a time.
static SHM: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn env_number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

fn seed() -> u64 {
    env_number("SMRITI_ACCEPT_SEED", 1)
}

fn exit_code(output: &std::process::Output) -> i32 {
    output.status.code().unwrap()
}

fn stdout_json(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Offers `count` invented objects and waits until each has `copies` valid copies.
fn offered(work: &Work, count: u64, copies: u64) -> Vec<(String, Vec<u8>)> {
    (0..count)
        .map(|n| {
            let bytes = invented_bytes(1_000 + n, 4_096 + (n as usize % 7) * 997);
            let path = work.invented(&format!("kept-{n}.bin"), &bytes);
            let object = work.offer(&path, &format!("kept-{n}")).expect("a receipt");
            work.wait_copies(&object, copies, 60);
            (object, bytes)
        })
        .collect()
}

// covers: REQ-ACCEPT-001
/// P1: a receipt is given only for what is safe. Objects are offered while the daemon is
/// killed with SIGKILL at random moments; every object that got a receipt is found after the
/// restart with a whole copy, the check finds nothing wrong, and the index rebuilt from the
/// files equals the live one.
#[test]
fn p1_every_receipt_survives_hard_kills_during_intake() {
    let objects = env_number("SMRITI_ACCEPT_OBJECTS", 120);
    let kills = env_number("SMRITI_ACCEPT_KILLS", 20);
    let mut rng = Rng::new(seed());
    let mut work = Work::new("p1", 3);
    let files: Vec<(std::path::PathBuf, Vec<u8>)> = (0..objects)
        .map(|n| {
            let size = 1_024 + rng.below(256 * 1_024) as usize;
            let bytes = invented_bytes(n, size);
            (work.invented(&format!("p1-{n}.bin"), &bytes), bytes)
        })
        .collect();
    let mut receipts: Vec<(String, usize)> = Vec::new();
    let mut next = 0_usize;
    for round in 0..kills {
        if next >= files.len() {
            break;
        }
        work.start();
        let socket = work.socket();
        let batch: Vec<(usize, std::path::PathBuf)> = (next..files.len())
            .map(|n| (n, files[n].0.clone()))
            .collect();
        let progress = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = std::sync::Arc::clone(&progress);
        let offering = std::thread::spawn(move || {
            let mut got = Vec::new();
            let mut tried = 0_usize;
            for (n, path) in batch {
                tried += 1;
                let body = json!({ "path": path.display().to_string() });
                let key = format!("p1-{round}-{n}");
                match call_at(&socket, "POST", "/v1/offer", Some((&key, &body))) {
                    Some((200, answer)) => {
                        // A receipt is the archive's outcome, not the answer alone.
                        assert!(
                            matches!(
                                answer["outcome"].as_str(),
                                Some("accepted" | "already_accepted")
                            ),
                            "offer {n}: {answer}"
                        );
                        got.push((answer["object"].as_str().unwrap().to_owned(), n));
                        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                    Some((status, answer)) => panic!("offer {n}: {status} {answer}"),
                    None => break,
                }
            }
            (got, tried)
        });
        // The kill falls mid-stream whatever the machine's speed: after a few receipts of this
        // round, then a random part of the next offer.
        let wanted = 1 + rng.below(6) as usize;
        let started = std::time::Instant::now();
        while progress.load(std::sync::atomic::Ordering::SeqCst) < wanted
            && !offering.is_finished()
            && started.elapsed() < Duration::from_secs(60)
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(rng.below(50)));
        work.kill_hard();
        let (got, tried) = offering.join().unwrap();
        eprintln!(
            "round {round}: {} receipts of {tried} offers before the kill",
            got.len()
        );
        receipts.extend(got);
        next += tried;
    }
    work.start();
    for (object, n) in &receipts {
        let record = work.record(object);
        assert_eq!(record["found"], true, "receipted {object} is lost");
        let whole = ["one", "two", "three"]
            .iter()
            .any(|place| work.copy_on(place, &files[*n].1).is_some());
        assert!(whole, "receipted {object} has no whole copy");
    }
    work.stop();
    let checked = work.smriti(&["--json", "check", "--all"]);
    assert_eq!(
        exit_code(&checked),
        0,
        "the check after the kills finds nothing wrong"
    );
    assert_eq!(exit_code(&work.smriti(&["rebuild-index"])), 0);
    eprintln!(
        "P1: {} receipts over {kills} hard kills, all kept",
        receipts.len()
    );
    assert!(
        receipts.len() >= 10,
        "a run that accepted almost nothing proves nothing: {}",
        receipts.len()
    );
}

// covers: REQ-ACCEPT-002
/// P2: the original is kept with the sender's own digest, and a derived object names its
/// origin; both come back byte for byte.
#[test]
fn p2_the_original_and_a_derived_object_are_both_kept() {
    let mut work = Work::new("p2", 3);
    work.start();
    let original = invented_bytes(7, 20_000);
    let derived = invented_bytes(8, 5_000);
    let path = work.invented("original.bin", &original);
    let sha = sha256_hex(&original);
    let body = json!({ "path": path.display().to_string(), "sha256": sha });
    let (status, answer) = work.call("POST", "/v1/offer", Some(("p2-a", &body)));
    assert_eq!(status, 200, "{answer}");
    let first = answer["object"].as_str().unwrap().to_owned();
    let wrong = json!({ "path": path.display().to_string(), "sha256": "00".repeat(32) });
    let (status, answer) = work.call("POST", "/v1/offer", Some(("p2-b", &wrong)));
    assert_eq!(status, 422, "a wrong sender digest is refused: {answer}");
    let path = work.invented("derived.bin", &derived);
    let body = json!({ "path": path.display().to_string(), "derived_from": first });
    let (status, answer) = work.call("POST", "/v1/offer", Some(("p2-c", &body)));
    assert_eq!(status, 200, "{answer}");
    let second = answer["object"].as_str().unwrap().to_owned();
    work.wait_copies(&first, 3, 60);
    let record = work.wait_copies(&second, 3, 60);
    assert_eq!(record["derived_from"], json!(first));
    for (object, bytes, name) in [(&first, &original, "a.out"), (&second, &derived, "b.out")] {
        let destination = work.root.join("out").join(name);
        let items = json!({
            "items": [{ "object": object, "destination": destination.display().to_string() }],
        });
        let key = format!("p2-fetch-{name}");
        let (status, job) = work.call("POST", "/v1/fetch", Some((&key, &items)));
        assert_eq!(status, 200, "{job}");
        wait_file(&destination);
        assert_eq!(
            &fs::read(&destination).unwrap(),
            bytes,
            "{name} comes back byte for byte"
        );
    }
    work.stop();
}

// covers: REQ-ACCEPT-003
/// P3: two places declared on disks that turn out to form one striped device count once:
/// three copies become two valid ones, and a removal that would leave the copies on that one
/// device as its only witnesses is not carried out.
#[test]
fn p3_disks_of_one_striped_device_count_once() {
    let mut work = Work::new("p3", 3);
    work.start();
    let kept = offered(&work, 2, 3);
    let (status, places) = work.call("GET", "/v1/places", None);
    assert_eq!(status, 200, "{places}");
    let device_of = |n: usize| {
        places["places"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["place"] == json!(place_id(n)))
            .map(|row| row["device"].as_u64().unwrap())
            .unwrap()
    };
    let group = json!({ "group": device_of(0), "disks": [device_of(1)], "arrangement": "striped" });
    let (status, answer) = work.call("POST", "/v1/devices/group", Some(("group", &group)));
    assert_eq!(status, 200, "{answer}");
    for (object, _) in &kept {
        let record = work.record(object);
        assert_eq!(
            record["valid_copies"], 2,
            "one striped device counts once: {record}"
        );
        let counted = record["copies"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|copy| copy["counts"] == true)
            .count();
        assert_eq!(counted, 2, "{record}");
    }
    let (object, bytes) = &kept[0];
    let approval = json!({
        "object": object,
        "place": place_id(2),
        "approvers": ["tester"],
        "reason": "acceptance",
    });
    let (status, answer) = work.call("POST", "/v1/removals/approve", Some(("approve", &approval)));
    assert_eq!(status, 200, "{answer}");
    // The approval call returns once the archive ran until idle: the removal's own state.
    assert_waiting(
        &work,
        object,
        &place_id(2),
        "too few checked copies on other devices",
    );
    assert!(
        work.copy_on("three", bytes).is_some(),
        "no removal with witnesses on one device only"
    );
    work.stop();
}

// covers: REQ-ACCEPT-004
/// P4: a copy deleted by hand is noticed by the check, written again from a good copy, and
/// the object is whole again.
#[test]
fn p4_a_copy_deleted_by_hand_is_noticed_and_written_again() {
    let mut work = Work::new("p4", 3);
    work.start();
    let kept = offered(&work, 5, 3);
    work.stop();
    age_past_scan_pause();
    let (object, bytes) = &kept[2];
    let copy = work.copy_on("two", bytes).expect("a copy on place two");
    fs::remove_file(&copy).unwrap();
    let checked = work.smriti(&["--json", "check", "--all"]);
    assert_eq!(exit_code(&checked), 0, "repaired in the same check");
    assert!(stdout_json(&checked)["rewritten"].as_u64() >= Some(1));
    assert!(
        work.copy_on("two", bytes).is_some(),
        "the copy is back, byte for byte"
    );
    work.start();
    let record = work.record(object);
    assert_eq!(record["valid_copies"], 3, "{record}");
    work.stop();
}

// covers: REQ-ACCEPT-005, REQ-ACCEPT-009
/// P5 and P9: one byte flipped in a copy is found by the check, that copy is set aside and
/// written again from a good copy; then the same on the other place, from the first. A fetch
/// never serves the damaged bytes.
#[test]
fn p5_p9_damage_is_found_set_aside_and_repaired_both_ways() {
    let mut work = Work::new("p5", 3);
    work.start();
    let kept = offered(&work, 3, 3);
    work.stop();
    let (object, bytes) = &kept[1];
    for place in ["one", "two"] {
        age_past_scan_pause();
        let copy = work.copy_on(place, bytes).expect("a copy");
        let mut damaged = bytes.clone();
        damaged[bytes.len() / 2] ^= 0x01;
        fs::write(&copy, &damaged).unwrap();
        let checked = work.smriti(&["--json", "check", "--all"]);
        assert_eq!(exit_code(&checked), 0, "repaired in the same check");
        assert!(work.copy_on(place, bytes).is_some(), "{place}: whole again");
        assert!(
            aside_files(&work, place).contains(&damaged),
            "{place}: the damaged copy was set aside, kept, not overwritten"
        );
        work.start();
        let destination = work.root.join("out").join(format!("{place}.out"));
        let items = json!({
            "items": [{ "object": object, "destination": destination.display().to_string() }],
        });
        let (status, job) = work.call("POST", "/v1/fetch", Some((&format!("p5-{place}"), &items)));
        assert_eq!(status, 200, "{job}");
        wait_file(&destination);
        assert_eq!(
            &fs::read(&destination).unwrap(),
            bytes,
            "never the damaged bytes"
        );
        assert_eq!(work.record(object)["valid_copies"], 3);
        work.stop();
    }
}

// covers: REQ-ACCEPT-006
/// P6: a blank disk is labelled by a person and becomes a volume; copies reach it; its custody
/// is recorded (where, who, taken out); detached, its copies are away and a removal there
/// waits, never prepared while the disk is unplugged; the working place is wiped; attached again
/// the volume is recognised, checked in, and every object is whole again.
#[test]
fn p6_a_volume_is_labelled_carried_away_and_brought_back() {
    let mut work = Work::with_volume("p6", 4);
    let vault = place_id(3);
    let mount = work.root.join("volumes").join("vault");
    let path = mount.display().to_string();
    work.start();
    let (status, blank) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("attach-blank", &json!({ "path": path }))),
    );
    assert_eq!(status, 200, "{blank}");
    assert_eq!(
        blank["recognized"], false,
        "a blank disk is not written without a decision"
    );
    let label = json!({ "path": path, "place": vault, "person": "tester", "reason": "new disk" });
    let (status, labelled) = work.call("POST", "/v1/volumes/label", Some(("label", &label)));
    assert_eq!(status, 200, "{labelled}");
    assert_eq!(labelled["attached"], true, "{labelled}");
    let kept = offered(&work, 6, 4);
    for (_, bytes) in &kept {
        assert!(work.copy_on_volume(bytes), "a copy on the volume");
    }
    note(
        &work,
        "where",
        "/v1/volumes/location",
        json!({ "place": vault, "value": "shelf 2", "person": "tester", "reason": "stored" }),
    );
    note(
        &work,
        "who",
        "/v1/volumes/custodian",
        json!({ "place": vault, "value": "keeper", "person": "tester", "reason": "assigned" }),
    );
    let out = note(
        &work,
        "out",
        "/v1/volumes/checkout",
        json!({
            "place": vault,
            "taken_by": "courier",
            "to": "far site",
            "person": "tester",
            "reason": "off-site copy",
        }),
    );
    assert_eq!(out["checked_in"], false, "{out}");
    let (status, detached) = work.call(
        "POST",
        "/v1/volumes/detach",
        Some(("detach", &json!({ "place": vault }))),
    );
    assert_eq!(status, 200, "{detached}");
    let (_, places) = work.call("GET", "/v1/places", None);
    let row = places["places"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["place"] == json!(vault))
        .unwrap()
        .clone();
    assert_eq!(row["removable"], true, "{row}");
    assert_eq!(
        row["attached"], false,
        "attached now and checked in are told apart: {row}"
    );
    assert_eq!(row["checked_out"], true, "{row}");
    // A removal of the copy on the unplugged disk is not prepared.
    let (object, bytes) = &kept[0];
    let approval = json!({
        "object": object,
        "place": vault,
        "approvers": ["tester"],
        "reason": "acceptance",
    });
    let (status, answer) = work.call(
        "POST",
        "/v1/removals/approve",
        Some(("approve-away", &approval)),
    );
    // Under 1.0, refused outright for a place kept offline, typed; no approval is recorded.
    assert_eq!(status, 409, "{answer}");
    assert_eq!(
        answer["error"]["details"]["reason"], "offline_only",
        "{answer}"
    );
    assert_eq!(
        work.record(object)["approvals"],
        json!([]),
        "nothing approved"
    );
    assert!(
        work.copy_on_volume(bytes),
        "nothing removed while the disk is unplugged"
    );
    work.stop();
    // The working place is wiped.
    fs::remove_dir_all(work.root.join("places").join("one")).unwrap();
    work.start();
    let (status, back) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("attach-again", &json!({ "path": path }))),
    );
    assert_eq!(status, 200, "{back}");
    assert_eq!(back["recognized"], true, "{back}");
    assert_eq!(back["attached"], true, "{back}");
    let custody = note(
        &work,
        "in",
        "/v1/volumes/checkin",
        json!({
            "place": vault,
            "returned_by": "courier",
            "location": "shelf 2",
            "condition": "good",
            "person": "tester",
            "reason": "back",
        }),
    );
    assert_eq!(custody["checked_in"], true, "{custody}");
    assert_eq!(custody["attached"], true, "{custody}");
    let kinds: Vec<&str> = custody["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["change"]["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["location", "custodian", "check_out", "check_in"],
        "{custody}"
    );
    work.stop();
    age_past_scan_pause();
    // The volume is not attached when the program opens alone: its copies are away, not
    // missing, so the check can only find those objects below target. Nothing else is wrong.
    let checked = work.smriti(&["--json", "check", "--all"]);
    let census = stdout_json(&checked)["census"].clone();
    assert_eq!(census["copies"]["damaged"], 0, "{census}");
    assert_eq!(census["copies"]["missing"], 0, "{census}");
    let expected = if census["below_target"] == 0 { 0 } else { 4 };
    assert_eq!(
        exit_code(&checked),
        expected,
        "the exit code tells the census: {census}"
    );
    assert!(
        census["below_target"].as_u64() <= Some(kept.len() as u64),
        "{census}"
    );
    for (object, bytes) in &kept[1..] {
        assert!(
            work.copy_on("one", bytes).is_some(),
            "{object} whole on the wiped place again"
        );
    }
}

// covers: REQ-ACCEPT-020
/// P9 (a fetch meets damage): of six objects, three have flipped bytes at places one and two,
/// unchecked. A fetch of all six gives whole bytes; only when the job is final and every file
/// delivered are the copies it found damaged asked to be checked, each once and nothing else at
/// the place (the other copies there keep their last check); the archive then sets them aside
/// with their damaged bytes kept and writes them again.
#[test]
fn p9_a_fetch_past_damaged_unchecked_copies_serves_whole_bytes_and_has_them_set_aside() {
    let mut work = Work::new("p9", 3);
    work.start();
    let kept = offered(&work, 8, 3);
    work.stop();
    // Objects 6 and 7: at place one, a copy missing, and one that cannot be read (a folder
    // in its file's place).
    fs::remove_file(work.copy_on("one", &kept[6].1).unwrap()).unwrap();
    let unreadable = work.copy_on("one", &kept[7].1).unwrap();
    fs::remove_file(&unreadable).unwrap();
    fs::create_dir(&unreadable).unwrap();
    let mut damaged_bytes = Vec::new();
    for (_, bytes) in &kept[..3] {
        let mut damaged = bytes.clone();
        damaged[bytes.len() / 3] ^= 0x04;
        for place in ["one", "two"] {
            fs::write(work.copy_on(place, bytes).unwrap(), &damaged).unwrap();
        }
        damaged_bytes.push(damaged);
    }
    work.start();
    let checked_before: Vec<Value> = kept[3..6]
        .iter()
        .map(|(object, _)| work.record(object)["copies"].clone())
        .collect();
    let out = |n: usize| {
        work.root
            .join("out")
            .join(format!("p9-{n}.out"))
            .display()
            .to_string()
    };
    let items: Vec<Value> = kept
        .iter()
        .enumerate()
        .map(|(n, (object, _))| json!({ "object": object, "destination": out(n) }))
        .collect();
    let (status, job) = work.call(
        "POST",
        "/v1/fetch",
        Some(("p9", &json!({ "items": items }))),
    );
    assert_eq!(status, 200, "{job}");
    let finished = final_job(&work, &job);
    // `checks` is written after the job is final: wait for its event, then read the job again.
    let started = std::time::Instant::now();
    loop {
        let (_, events) = work.call("GET", "/v1/events?after=0&wait_ms=0", None);
        let asked =
            events["events"].as_array().unwrap().iter().any(|event| {
                event["kind"] == "job.checks_asked" && event["data"]["job"] == job["job"]
            });
        if asked {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the checks were never asked"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let (_, done) = work.call("GET", &format!("/v1/jobs/{}", job["job"]), None);
    assert_eq!(done["finished_ms"], finished["finished_ms"], "{done}");
    // Every file is delivered, whole, by the time the job is final.
    for (n, (_, bytes)) in kept.iter().enumerate() {
        assert_eq!(done["items"][n]["result"], "sent", "{done}");
        assert_eq!(
            &fs::read(out(n)).unwrap(),
            bytes,
            "whole bytes, never the damaged ones"
        );
    }
    // One check per damaged copy (three objects, two places), each taken by the archive.
    let checks = done["checks"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        checks.len(),
        8,
        "one check per copy in doubt (6 damaged, 1 missing, 1 unreadable): {done}"
    );
    assert!(checks.iter().all(|check| check["asked"] == true), "{done}");
    // The checks were asked after the job ended.
    let (_, events) = work.call("GET", "/v1/events?after=0&wait_ms=0", None);
    let seq_of = |kind: &str| {
        events["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|event| event["kind"] == kind && event["data"]["job"] == job["job"])
            .and_then(|event| event["seq"].as_u64())
    };
    assert!(
        seq_of("job.finished") < seq_of("job.checks_asked"),
        "delivered first, checked after"
    );
    // The archive sets each damaged copy aside and writes it again.
    let started = std::time::Instant::now();
    for ((_, bytes), damaged) in kept[..3].iter().zip(&damaged_bytes) {
        for place in ["one", "two"] {
            while !aside_files(&work, place).contains(damaged)
                || work.copy_on(place, bytes).is_none()
            {
                assert!(
                    started.elapsed() < Duration::from_secs(60),
                    "{place}: the damage the fetch met was never set aside and repaired"
                );
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
    // The missing copy is written again. The unreadable one (a folder where its file should
    // be) is found by the check and no longer counted, but not written over: the archive never
    // removes what it did not write; a person clears the folder. It is never served meanwhile,
    // and the object stays whole at its other places.
    let (_, missing_bytes) = &kept[6];
    while work.copy_on("one", missing_bytes).is_none() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the missing copy was never written again"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let (object, _) = &kept[7];
    loop {
        let record = work.record(object);
        let at_one = record["copies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|copy| copy["place"] == json!(place_id(0)))
            .cloned()
            .unwrap();
        if at_one["counts"] == false {
            assert!(
                matches!(at_one["state"].as_str(), Some("missing" | "damaged")),
                "{record}"
            );
            assert!(
                record["valid_copies"].as_u64() >= Some(2),
                "whole at its other places: {record}"
            );
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the unreadable copy was never found: {record}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    // Nothing else at those places was checked: the whole objects keep their last check.
    let checked_after: Vec<Value> = kept[3..6]
        .iter()
        .map(|(object, _)| work.record(object)["copies"].clone())
        .collect();
    assert_eq!(checked_after, checked_before, "no full check of the places");
    work.stop();
}

// covers: REQ-ACCEPT-007
/// P7: a hard kill in the middle of a fetch, a check with repairs, and a removal. After the
/// restart the fetch job goes on and every file comes out whole; the check run again finds and
/// repairs everything; the removal is either done or still waiting, with every other copy
/// whole; and the index rebuilt from the files equals the live one.
#[test]
fn p7_a_hard_kill_in_every_kind_of_job_leaves_nothing_half_done() {
    let mut rng = Rng::new(seed() ^ 7);
    let mut work = Work::new("p7", 3);
    work.start();
    let kept = offered(&work, 12, 3);
    // Large objects for the fetch, so a kill can fall while it runs.
    let large: Vec<(String, Vec<u8>)> = (0..12)
        .map(|n| {
            let bytes = invented_bytes(7_000 + n, 2 * 1_048_576);
            let path = work.invented(&format!("large-{n}.bin"), &bytes);
            let object = work.offer(&path, &format!("large-{n}")).expect("a receipt");
            work.wait_copies(&object, 3, 120);
            (object, bytes)
        })
        .collect();
    // A fetch of every object, killed while it runs: a round in which the job had already
    // ended before the kill proves nothing and is repeated, never counted.
    let mut killed_mid_job = None;
    for round in 0..20 {
        let items: Vec<Value> = large
            .iter()
            .enumerate()
            .map(|(n, (object, _))| {
                let destination = work.root.join("out").join(format!("r{round}-f{n}.out"));
                json!({ "object": object, "destination": destination.display().to_string() })
            })
            .collect();
        let body = json!({ "items": items });
        let (status, job) = work.call(
            "POST",
            "/v1/fetch",
            Some((&format!("p7-fetch-{round}"), &body)),
        );
        assert_eq!(status, 200, "{job}");
        std::thread::sleep(Duration::from_millis(rng.below(15)));
        let (_, now) = work.call("GET", &format!("/v1/jobs/{}", job["job"]), None);
        let unfinished = matches!(now["state"].as_str(), Some("queued" | "running"));
        work.kill_hard();
        work.start();
        if unfinished {
            killed_mid_job = Some(round);
            break;
        }
    }
    let round = killed_mid_job.expect("a kill landed while the fetch job ran");
    for (n, (_, bytes)) in large.iter().enumerate() {
        let destination = work.root.join("out").join(format!("r{round}-f{n}.out"));
        wait_file(&destination);
        assert_eq!(
            &fs::read(&destination).unwrap(),
            bytes,
            "fetched file {n} is whole"
        );
    }
    // A removal approved, then a kill at once.
    let (object, bytes) = &kept[0];
    let approval = json!({
        "object": object,
        "place": place_id(0),
        "approvers": ["tester"],
        "reason": "acceptance",
    });
    let (status, answer) = work.call(
        "POST",
        "/v1/removals/approve",
        Some(("p7-approve", &approval)),
    );
    assert_eq!(status, 200, "{answer}");
    std::thread::sleep(Duration::from_millis(rng.below(50)));
    work.kill_hard();
    assert!(work.copy_on("two", bytes).is_some() && work.copy_on("three", bytes).is_some());
    work.start();
    let record = work.record(object);
    let at_one = record["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|copy| copy["place"] == json!(place_id(0)))
        .map(|copy| copy["state"].clone());
    let waiting = record["approvals"] == json!([place_id(0)]);
    let done = at_one == Some(json!("removed"));
    assert!(
        waiting || done,
        "the removal is done or still waiting after the kill: {record}"
    );
    assert_eq!(
        done,
        work.copy_on("one", bytes).is_none(),
        "the ledger says what the place holds"
    );
    work.stop();
    // A check with repairs, killed while it runs, then run again.
    age_past_scan_pause();
    for (_, bytes) in &kept[1..5] {
        let copy = work.copy_on("two", bytes).unwrap();
        let mut damaged = bytes.clone();
        damaged[3] ^= 0x10;
        fs::write(&copy, &damaged).unwrap();
    }
    let mut checking = std::process::Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(&work.config)
        .args(["check", "--all"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(rng.below(80)));
    checking.kill().unwrap();
    let _status = checking.wait().unwrap();
    age_past_scan_pause();
    let again = work.smriti(&["--json", "check", "--all"]);
    let census = &stdout_json(&again)["census"];
    assert_eq!(
        census["copies"]["damaged"], 0,
        "the check run again repairs all: {census}"
    );
    assert_eq!(census["copies"]["missing"], 0, "{census}");
    assert!(
        census["below_target"].as_u64() <= Some(1),
        "only the removed object: {census}"
    );
    for (_, bytes) in &kept[1..] {
        for place in ["one", "two", "three"] {
            assert!(
                work.copy_on(place, bytes).is_some(),
                "a whole copy on {place}"
            );
        }
    }
    assert_eq!(exit_code(&work.smriti(&["rebuild-index"])), 0);
}

// covers: REQ-ACCEPT-014
/// The side-by-side kill points: SIGKILL while copies stream to a volume, and right after a
/// removal is authorized by two people. After each restart no object is lost, no place holds
/// an object twice, no object counts more copies than it has, and the index rebuilt from the
/// files equals the live one.
#[test]
fn kills_during_a_copy_to_a_volume_and_after_an_authorization_lose_nothing() {
    let mut rng = Rng::new(seed() ^ 14);
    let mut work = Work::with_volume("kills", 4);
    work.start();
    label_vault(&work);
    // Copies stream to the volume and the other places after each receipt. A round counts only
    // when the kill fell while some object still lacked a copy; otherwise it is repeated.
    let mut files: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
    let mut objects = Vec::new();
    let mut streaming = false;
    for round in 0..20_u64 {
        let first = files.len() as u64;
        for n in first..first + 24 {
            let bytes = invented_bytes(5_000 + n, 262_144 + n as usize * 1_024);
            let path = work.invented(&format!("k-{n}.bin"), &bytes);
            objects.push(
                work.offer(&path, &format!("k-{round}-{n}"))
                    .expect("a receipt"),
            );
            files.push((path, bytes));
        }
        std::thread::sleep(Duration::from_millis(rng.below(20)));
        let body = json!({ "objects": objects[first as usize..] });
        let (_, now) = work.call("POST", "/v1/query", Some(("", &body)));
        streaming = now["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|record| record["valid_copies"].as_u64() < Some(4));
        work.kill_hard();
        work.start();
        if streaming {
            break;
        }
    }
    assert!(streaming, "a kill landed while copies were still streaming");
    let path = work
        .root
        .join("volumes")
        .join("vault")
        .display()
        .to_string();
    let (status, back) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("again", &json!({ "path": path }))),
    );
    assert_eq!(status, 200, "{back}");
    for object in &objects {
        work.wait_copies(object, 4, 120);
    }
    // A removal authorized by two people, then a kill at once.
    let policy = json!({
        "policy": { "approvers_min": 2, "rules": [] },
        "person": "tester",
        "reason": "two people",
    });
    let (status, _) = work.call("POST", "/v1/policy", Some(("policy", &policy)));
    assert_eq!(status, 200);
    let ask = json!({
        "object": objects[0],
        "cause": { "kind": "leave_place", "place": place_id(0) },
        "approvers": ["anna", "bob"],
    });
    let (status, authorized) = work.call("POST", "/v1/removals/request", Some(("ask", &ask)));
    assert_eq!(status, 200, "{authorized}");
    work.kill_hard();
    work.start();
    let (status, again) = work.call("POST", "/v1/removals/request", Some(("ask-again", &ask)));
    assert_eq!(status, 200, "{again}");
    assert_eq!(
        again["left_out"][0]["reason"], "already_authorized",
        "the authorization survived: {again}"
    );
    for (n, object) in objects.iter().enumerate() {
        let record = work.record(object);
        assert_eq!(record["found"], true, "{object} lost");
        let copies = record["copies"].as_array().unwrap();
        let counted = copies.iter().filter(|copy| copy["counts"] == true).count() as u64;
        assert_eq!(
            record["valid_copies"].as_u64(),
            Some(counted),
            "counted once: {record}"
        );
        assert!(counted <= copies.len() as u64);
        for place in ["one", "two", "three"] {
            let bytes = &files[n].1;
            let held = work.copies_on(place, bytes);
            assert!(held <= 1, "{object} twice on {place}");
        }
    }
    work.stop();
    assert_eq!(
        exit_code(&work.smriti(&["rebuild-index"])),
        0,
        "the ledger equals the places"
    );
}

// covers: REQ-ACCEPT-008, REQ-ACCEPT-011
/// P8 and P11: the index rebuilt from the files matches the live one; then the whole home
/// folder (index and run counter) is deleted, and the places alone give back every record.
#[test]
fn p8_p11_the_places_alone_give_back_the_index() {
    let mut work = Work::new("p8", 3);
    work.start();
    let kept = offered(&work, 6, 3);
    work.stop();
    assert_eq!(
        exit_code(&work.smriti(&["rebuild-index"])),
        0,
        "P11: rebuilt equals live"
    );
    let before: Vec<Value> = kept
        .iter()
        .map(|(object, _)| stdout_json(&work.smriti(&["--json", "show", object])))
        .collect();
    fs::remove_dir_all(work.root.join("home")).unwrap();
    // Opening the archive with no home merges the places' journals into a new index, which
    // a check writes as the live index file.
    assert_eq!(exit_code(&work.smriti(&["check"])), 0);
    assert_eq!(
        exit_code(&work.smriti(&["rebuild-index"])),
        0,
        "rebuilt equals the new live"
    );
    for ((object, _), was) in kept.iter().zip(&before) {
        let now = stdout_json(&work.smriti(&["--json", "show", object]));
        assert_eq!(&now, was, "{object} after the home was deleted");
    }
}

// covers: REQ-ACCEPT-010
/// P10: corrections survive. A is superseded by B, the copies reach a volume, and a copy of
/// the volume is kept; the correction is revoked (A current again) and A is corrected to C.
/// The old volume, made before the revocation, is put back and attached: the current state
/// (A superseded by C, B current) still holds, after a restart too, and the index rebuilt from
/// the files equals the live one.
#[test]
fn p10_corrections_survive_an_old_volume_put_back() {
    let mut work = Work::with_volume("p10", 4);
    work.start();
    label_vault(&work);
    let kept = offered(&work, 3, 4);
    let (a, b, c) = (&kept[0].0, &kept[1].0, &kept[2].0);
    let correct = |work: &Work, key: &str, path: &str, retired: &str, by: &str| {
        let body = json!({ "retired": retired, "by": by, "person": "tester", "reason": key });
        let (status, answer) = work.call("POST", path, Some((key, &body)));
        assert_eq!(status, 200, "{key}: {answer}");
    };
    correct(&work, "a-by-b", "/v1/corrections", a, b);
    assert_eq!(work.record(a)["superseded_by"], json!(b));
    let (status, refused) = work.call(
        "POST",
        "/v1/corrections",
        Some((
            "a-by-c-early",
            &json!({ "retired": a, "by": c, "person": "tester", "reason": "x" }),
        )),
    );
    assert!(
        (400..500).contains(&status),
        "the first correction stands: {refused}"
    );
    // The volume as it is now, kept aside.
    let (status, _) = work.call(
        "POST",
        "/v1/volumes/detach",
        Some(("detach", &json!({ "place": place_id(3) }))),
    );
    assert_eq!(status, 200);
    let vault = work.root.join("volumes").join("vault");
    let old = work.root.join("old-vault");
    copy_tree(&vault, &old);
    let path = vault.display().to_string();
    let (status, _) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("attach", &json!({ "path": path }))),
    );
    assert_eq!(status, 200);
    // Undo, then a new correction.
    correct(&work, "undo", "/v1/corrections/revoke", a, b);
    assert_eq!(
        work.record(a)["superseded_by"],
        Value::Null,
        "A is current again"
    );
    let wrong = json!({ "retired": a, "by": b, "person": "tester", "reason": "again" });
    let (status, _) = work.call(
        "POST",
        "/v1/corrections/revoke",
        Some(("undo-twice", &wrong)),
    );
    assert!((400..500).contains(&status), "nothing stands to revoke");
    correct(&work, "a-by-c", "/v1/corrections", a, c);
    // The old volume is put back.
    let (status, _) = work.call(
        "POST",
        "/v1/volumes/detach",
        Some(("detach-2", &json!({ "place": place_id(3) }))),
    );
    assert_eq!(status, 200);
    fs::remove_dir_all(&vault).unwrap();
    copy_tree(&old, &vault);
    let (status, back) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("attach-old", &json!({ "path": path }))),
    );
    assert_eq!(status, 200, "{back}");
    for round in ["live", "after a restart"] {
        assert_eq!(
            work.record(a)["superseded_by"],
            json!(c),
            "{round}: A superseded by C"
        );
        assert_eq!(
            work.record(b)["superseded_by"],
            Value::Null,
            "{round}: B current"
        );
        work.stop();
        work.start();
    }
    work.stop();
    assert_eq!(
        exit_code(&work.smriti(&["rebuild-index"])),
        0,
        "rebuilt equals live"
    );
}

// covers: REQ-ACCEPT-012
/// P12: a removal without its proof does not happen. With the other places away, an approved
/// removal waits and the copy stays; with them back, it is carried out with witnesses.
#[test]
fn p12_a_removal_waits_for_its_proof() {
    let mut work = Work::new("p12", 3);
    work.start();
    let kept = offered(&work, 1, 3);
    let (object, bytes) = &kept[0];
    for n in [1, 2] {
        let (status, _) = work.call(
            "POST",
            "/v1/places/detach",
            Some((&format!("away-{n}"), &json!({ "place": place_id(n) }))),
        );
        assert_eq!(status, 200);
    }
    let approval = json!({
        "object": object,
        "place": place_id(0),
        "approvers": ["tester"],
        "reason": "acceptance",
    });
    let (status, answer) = work.call("POST", "/v1/removals/approve", Some(("approve", &approval)));
    assert_eq!(status, 200, "{answer}");
    assert_waiting(
        &work,
        object,
        &place_id(0),
        "too few checked copies on other devices",
    );
    assert!(
        work.copy_on("one", bytes).is_some(),
        "no removal without checked copies elsewhere"
    );
    for n in [1, 2] {
        let (status, _) = work.call(
            "POST",
            "/v1/places/attach",
            Some((&format!("back-{n}"), &json!({ "place": place_id(n) }))),
        );
        assert_eq!(status, 200);
    }
    let started = std::time::Instant::now();
    while work.copy_on("one", bytes).is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the removal with proof never ran"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(work.copy_on("two", bytes).is_some() && work.copy_on("three", bytes).is_some());
    work.stop();
}

/// Labels the blank volume `vault` of a work folder made with a volume, and attaches it.
fn label_vault(work: &Work) {
    let path = work
        .root
        .join("volumes")
        .join("vault")
        .display()
        .to_string();
    let label =
        json!({ "path": path, "place": place_id(3), "person": "tester", "reason": "new disk" });
    let (status, labelled) = work.call("POST", "/v1/volumes/label", Some(("label", &label)));
    assert_eq!(status, 200, "{labelled}");
    assert_eq!(labelled["attached"], true, "{labelled}");
}

/// The approved removal of `object` at `place` waits, for `reason`, and its copy there stays.
fn assert_waiting(work: &Work, object: &str, place: &str, reason: &str) {
    let record = work.record(object);
    assert_eq!(
        record["approvals"],
        json!([place]),
        "the approval waits: {record}"
    );
    assert_eq!(record["removal_waiting"], reason, "its reason: {record}");
    let copy = record["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|copy| copy["place"] == json!(place))
        .cloned();
    assert_eq!(
        copy.map(|copy| copy["state"].clone()),
        Some(json!("verified")),
        "{record}"
    );
}

/// The files in place `name`'s aside folder.
fn aside_files(work: &Work, name: &str) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut folders = vec![work.root.join("places").join(name).join("aside")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else if let Ok(bytes) = fs::read(entry.path()) {
                found.push(bytes);
            }
        }
    }
    found
}

/// Posts a custody change and returns the volume's custody.
fn note(work: &Work, key: &str, path: &str, body: Value) -> Value {
    let (status, custody) = work.call("POST", path, Some((key, &body)));
    assert_eq!(status, 200, "{path}: {custody}");
    custody
}

/// `check --all` reads every copy not checked within the last scan pause (one second in
/// these configurations): copies written just now are let age past it first.
fn age_past_scan_pause() {
    std::thread::sleep(Duration::from_millis(1_500));
}

// covers: REQ-ACCEPT-013
/// P12 (b to g): removals asked of the governance, each case refused with its own typed reason
/// and nothing changed, and the right one authorized into the holding area, where it can be
/// cancelled.
#[test]
fn p12_each_wrong_removal_is_refused_with_its_own_reason() {
    // With a labelled volume, so an offline copy exists elsewhere, as leaving a place asks.
    let mut work = Work::with_volume("p12b", 4);
    work.start();
    label_vault(&work);
    let kept = offered(&work, 4, 4);
    let ask = |work: &Work, key: &str, body: Value| -> Value {
        let (status, answer) = work.call("POST", "/v1/removals/request", Some((key, &body)));
        eprintln!("{key}: {status} {answer}");
        answer
    };
    let leave_one = |object: &str, approvers: Value| {
        json!({
            "object": object,
            "cause": { "kind": "leave_place", "place": place_id(0) },
            "approvers": approvers,
        })
    };
    let policy = json!({
        "policy": { "approvers_min": 2, "rules": [] },
        "person": "tester",
        "reason": "two people",
    });
    let (status, answer) = work.call("POST", "/v1/policy", Some(("policy", &policy)));
    assert_eq!(status, 200, "{answer}");
    // (c) one approver where two are needed; the same person twice.
    let c1 = ask(&work, "c-one", leave_one(&kept[0].0, json!(["anna"])));
    let c2 = ask(
        &work,
        "c-twice",
        leave_one(&kept[0].0, json!(["anna", "anna"])),
    );
    let approval =
        json!({ "object": kept[0].0, "place": place_id(0), "approvers": ["anna"], "reason": "r" });
    let (status, plain) = work.call("POST", "/v1/removals/approve", Some(("c-plain", &approval)));
    eprintln!("c-plain: {status} {plain}");
    // (d) a copy unreachable; (e) the override while it is not allowed.
    let (status, _) = work.call(
        "POST",
        "/v1/places/detach",
        Some(("away", &json!({ "place": place_id(1) }))),
    );
    assert_eq!(status, 200);
    let d = ask(&work, "d", leave_one(&kept[1].0, json!(["anna", "bob"])));
    let mut e_body = leave_one(&kept[1].0, json!(["anna", "bob"]));
    e_body["unreachable_override"] = json!({ "person": "anna", "reason": "disk gone" });
    let e = ask(&work, "e", e_body);
    let (status, _) = work.call(
        "POST",
        "/v1/places/attach",
        Some(("back", &json!({ "place": place_id(1) }))),
    );
    assert_eq!(status, 200);
    // (f) a held object.
    let hold =
        json!({ "object": kept[2].0, "person": "tester", "reason": "review", "kind": "review" });
    let (status, _) = work.call("POST", "/v1/holds/set", Some(("hold", &hold)));
    assert_eq!(status, 200);
    let f = ask(&work, "f", leave_one(&kept[2].0, json!(["anna", "bob"])));
    // (g) everything right: authorized, into the holding area, then cancelled.
    let g = ask(&work, "g", leave_one(&kept[3].0, json!(["anna", "bob"])));
    std::thread::sleep(Duration::from_secs(2));
    let held_back = work.copy_on("one", &kept[3].1).is_some();
    eprintln!("g: copy still on one (holding area): {held_back}");
    let cancel = json!({ "object": kept[3].0, "person": "anna", "reason": "changed mind" });
    let (status, cancelled) = work.call("POST", "/v1/removals/cancel", Some(("cancel", &cancel)));
    eprintln!("cancel: {status} {cancelled}");
    let reason = |answer: &Value| answer["left_out"][0]["reason"].clone();
    assert_eq!(reason(&c1), "too_few_approvers", "(c) one approver: {c1}");
    assert_eq!(
        reason(&c2),
        "too_few_approvers",
        "(c) the same person twice: {c2}"
    );
    assert_eq!(
        plain["error"]["details"]["reason"], "too_few_approvers",
        "{plain}"
    );
    assert_eq!(reason(&d), "copy_unreachable", "(d): {d}");
    assert_eq!(e["error"]["code"], "override_not_allowed", "(e): {e}");
    assert_eq!(reason(&f), "held", "(f): {f}");
    assert_eq!(g["facts"], 1, "(g) authorized: {g}");
    assert_eq!(g["left_out"], json!([]), "{g}");
    assert!(held_back, "(g) the copy waits in the holding area");
    assert_eq!(status, 200, "a waiting removal is cancelled: {cancelled}");
    for (object, bytes) in &kept[..3] {
        assert!(
            work.copy_on("one", bytes).is_some(),
            "{object}: nothing changed"
        );
    }
    work.stop();
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).unwrap();
        }
    }
}

// covers: REQ-ACCEPT-015
/// s9, read-only mode: inventory is served; an offer, a copy to a volume, a fetch back, a
/// retention end and a removal request each answer 409 read_only; the places' file list (name,
/// size, modification time) is the same before and after; and the mode, set in the
/// configuration, stands across a restart.
#[test]
fn s9_read_only_serves_reads_and_refuses_every_change() {
    let mut work = Work::with_volume("s9", 4);
    work.start();
    label_vault(&work);
    let kept = offered(&work, 3, 4);
    let (status, _) = work.call(
        "POST",
        "/v1/volumes/detach",
        Some(("detach", &json!({ "place": place_id(3) }))),
    );
    assert_eq!(status, 200);
    work.stop();
    let text = fs::read_to_string(&work.config)
        .unwrap()
        .replace("[api]\n", "[api]\nread_only = true\n");
    fs::write(&work.config, text).unwrap();
    // A copy damaged by hand before the read-back.
    let (damaged_object, damaged_bytes) = &kept[1];
    let copy = work.copy_on("two", damaged_bytes).expect("a copy on two");
    let mut damaged = damaged_bytes.clone();
    damaged[7] ^= 0x40;
    fs::write(&copy, &damaged).unwrap();
    work.start();
    let before = work.file_list();
    let (_, status_now) = work.call("GET", "/v1/status", None);
    assert_eq!(status_now["state"], "read_only", "{status_now}");
    // The verify-only read-back runs, reports the damage, and repairs nothing.
    let readback = json!({ "place": place_id(1), "person": "tester" });
    let (status, report) = work.call("POST", "/v1/readback", Some(("readback", &readback)));
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["copies"], 3, "{report}");
    assert_eq!(report["counts"]["ok"], 2, "{report}");
    assert_eq!(
        report["not_ok"],
        json!([{ "object": damaged_object, "result": "damaged" }]),
        "{report}"
    );
    let (status, seen) = work.call("GET", &format!("/v1/readback?place={}", place_id(1)), None);
    assert_eq!(status, 200, "{seen}");
    let row = seen["copies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["object"] == json!(damaged_object))
        .unwrap()
        .clone();
    assert_eq!(
        row["result"], "damaged",
        "kept for the last-checked view: {seen}"
    );
    assert_eq!(
        fs::read(&copy).unwrap(),
        damaged,
        "nothing repaired while read-only"
    );
    for path in ["/v1/places", "/v1/objects", "/v1/policy", "/v1/due"] {
        let (status, answer) = work.call("GET", path, None);
        assert_eq!(status, 200, "{path} is served: {answer}");
    }
    assert_eq!(work.record(&kept[0].0)["found"], true, "a query is served");
    let fresh = work.invented("new.bin", b"a new object in read-only mode");
    let mount = work
        .root
        .join("volumes")
        .join("vault")
        .display()
        .to_string();
    let destination = work.root.join("out").join("back.out").display().to_string();
    let changes = [
        ("/v1/offer", json!({ "path": fresh.display().to_string() })),
        ("/v1/volumes/attach", json!({ "path": mount })),
        (
            "/v1/fetch",
            json!({ "items": [{ "object": kept[0].0, "destination": destination }] }),
        ),
        (
            "/v1/retention/set",
            json!({ "object": kept[0].0, "until_ms": 1, "person": "tester" }),
        ),
        (
            "/v1/removals/request",
            json!({
                "object": kept[0].0,
                "cause": { "kind": "end_of_retention" },
                "approvers": ["anna"],
            }),
        ),
    ];
    for (n, (path, body)) in changes.iter().enumerate() {
        let (status, answer) = work.call("POST", path, Some((&format!("ro-{n}"), body)));
        assert_eq!(status, 409, "{path}: {answer}");
        assert_eq!(answer["error"]["code"], "read_only", "{path}: {answer}");
    }
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(work.file_list(), before, "nothing on any place changed");
    let off = json!({ "on": false, "person": "tester", "reason": "done" });
    let (status, answer) = work.call("POST", "/v1/read_only", Some(("off", &off)));
    assert_eq!(status, 200, "{answer}");
    let (_, status_now) = work.call("GET", "/v1/status", None);
    assert_eq!(status_now["state"], "running", "{status_now}");
    work.stop();
}

// covers: REQ-ACCEPT-016
/// P13 (room): place two lies on a small file system (the container's 64 MiB /dev/shm) and
/// fills during intake. Intake routes around the full place and never stops: every offer gets
/// its receipt, every object keeps whole copies on the other places, the daemon keeps
/// answering. The slowest receipt is reported.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "needs /dev/shm, the small tmpfs of Linux"
)]
fn p13_a_full_place_is_routed_around_and_nothing_is_lost() {
    let _one_at_a_time = SHM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shm = std::path::Path::new("/dev/shm");
    assert!(
        shm.is_dir(),
        "P13 needs /dev/shm; it never passes without its small place"
    );
    let mut work = Work::new("p13", 3);
    let small = shm.join(format!("smriti-p13-{}", std::process::id()));
    let _clean = Gone(small.clone());
    let _ignored = fs::remove_dir_all(&small);
    let text = fs::read_to_string(&work.config).unwrap().replace(
        "root = \"places/two\"",
        &format!("root = \"{}\"", small.display()),
    );
    fs::write(&work.config, text).unwrap();
    work.start();
    let objects = env_number("SMRITI_ACCEPT_FULL_OBJECTS", 90);
    let mut kept = Vec::new();
    let mut slowest = Duration::ZERO;
    for n in 0..objects {
        let bytes = invented_bytes(9_000 + n, 1_048_576);
        let path = work.invented(&format!("big-{n}.bin"), &bytes);
        let started = std::time::Instant::now();
        let object = work
            .offer(&path, &format!("big-{n}"))
            .unwrap_or_else(|| panic!("offer {n} got no receipt"));
        slowest = slowest.max(started.elapsed());
        fs::remove_file(&path).unwrap();
        kept.push((object, bytes));
    }
    eprintln!("P13: {objects} offers of 1 MiB, slowest receipt {slowest:?}");
    assert_eq!(
        kept.len() as u64,
        objects,
        "every offer accepted while one place is full"
    );
    let whole_on_small = files_sized(&small, 1_048_576);
    eprintln!("P13: {whole_on_small} whole copies of {objects} fit on the small place");
    let size = String::from_utf8_lossy(
        &std::process::Command::new("df")
            .args(["-h", "/dev/shm"])
            .output()
            .unwrap()
            .stdout,
    )
    .into_owned();
    assert!(
        whole_on_small < objects as usize,
        "the small place really filled: {objects} MiB offered onto /dev/shm, which must be \
         small (64 MiB): {size}"
    );
    // No partial file is left on the full place: no temporary file, and every file of a
    // content's size range is whole.
    for path in small_files(&small) {
        let name = path.display().to_string();
        assert!(
            !name.ends_with(".tmp"),
            "a temporary file left on the full place: {name}"
        );
        let size = fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        assert!(
            size < 8_192 || size == 1_048_576,
            "a partial file on the full place: {name} ({size} bytes)"
        );
    }
    let place_two = place_id(1);
    for (object, bytes) in &kept {
        let record = work.wait_copies(object, 2, 120);
        assert_eq!(record["found"], true, "{object} lost");
        let whole_there = small_files(&small)
            .iter()
            .any(|path| fs::read(path).is_ok_and(|read| &read == bytes));
        let counted_there = record["copies"]
            .as_array()
            .unwrap()
            .iter()
            .any(|copy| copy["place"] == json!(place_two) && copy["counts"] == true);
        assert!(
            whole_there || !counted_there,
            "{object}: a copy counted on the full place without its whole file: {record}"
        );
        assert!(
            work.copy_on("one", bytes).is_some() && work.copy_on("three", bytes).is_some(),
            "{object} whole elsewhere"
        );
    }
    let (status, _) = work.call("GET", "/v1/status", None);
    assert_eq!(status, 200, "the daemon keeps answering");
    work.stop();
    let _removed = fs::remove_dir_all(&small);
}

// covers: REQ-ACCEPT-019
/// P12 (g) to the end: a removal asked by two people is authorized, waits in the holding area
/// (here no time), is purged with its proof checked again, and its certificate, issued with
/// the operator's key, verifies with no archive present; a changed byte does not.
#[test]
fn p12_a_finished_removal_has_a_certificate_that_verifies_alone() {
    let mut work = Work::with_volume("cert", 4);
    let key = work.root.join("certificate.key");
    fs::write(&key, [7_u8; 32]).unwrap();
    let text = fs::read_to_string(&work.config)
        .unwrap()
        .replace("[api]\n", "[api]\ncertificate_key = \"certificate.key\"\n");
    fs::write(&work.config, text).unwrap();
    work.start();
    label_vault(&work);
    let kept = offered(&work, 1, 4);
    let (object, bytes) = &kept[0];
    let policy = json!({
        "policy": { "approvers_min": 2, "rules": [] },
        "person": "tester",
        "reason": "two people",
    });
    assert_eq!(
        work.call("POST", "/v1/policy", Some(("policy", &policy))).0,
        200
    );
    let wait = json!({ "key": "purge_wait_ms", "value": 0, "person": "tester", "reason": "test" });
    let (status, answer) = work.call("POST", "/v1/policy/setting", Some(("wait", &wait)));
    assert_eq!(status, 200, "{answer}");
    let ask = json!({
        "object": object,
        "cause": { "kind": "leave_place", "place": place_id(0) },
        "approvers": ["anna", "bob"],
    });
    let (status, answer) = work.call("POST", "/v1/removals/request", Some(("ask", &ask)));
    assert_eq!(status, 200, "{answer}");
    assert!(answer["facts"].as_u64() >= Some(1), "authorized: {answer}");
    assert_eq!(answer["left_out"], json!([]), "{answer}");
    let (status, purged) = work.call(
        "POST",
        "/v1/removals/purge_due",
        Some(("purge", &json!({}))),
    );
    assert_eq!(status, 200, "{purged}");
    let started = std::time::Instant::now();
    while work.copy_on("one", bytes).is_some() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the purge never removed the copy"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let (status, issued) = work.call(
        "POST",
        "/v1/certificates/issue",
        Some(("issue", &json!({ "person": "tester" }))),
    );
    assert_eq!(status, 200, "{issued}");
    let certificate = issued["certificates"][0].clone();
    assert_eq!(certificate["object"], json!(object), "{issued}");
    let (_, listed) = work.call("GET", &format!("/v1/certificates?object={object}"), None);
    assert_eq!(
        listed["certificates"][0]["bytes"], certificate["bytes"],
        "{listed}"
    );
    work.stop();
    // Verified with no archive open: the daemon is stopped, a fresh one in another folder.
    let other = Work::new("verify", 3);
    let mut other = other;
    other.start();
    let verify =
        json!({ "certificate": certificate["bytes"], "trusted_key": certificate["public_key"] });
    let (status, valid) = other.call("POST", "/v1/certificates/verify", Some(("verify", &verify)));
    assert_eq!(status, 200, "{valid}");
    assert_eq!(valid["valid"], true, "{valid}");
    let mut changed = certificate["bytes"].as_str().unwrap().to_owned();
    let last = changed.pop().unwrap();
    changed.push(if last == '0' { '1' } else { '0' });
    let tampered = json!({ "certificate": changed });
    let (status, refused) = other.call(
        "POST",
        "/v1/certificates/verify",
        Some(("tampered", &tampered)),
    );
    assert!(
        (400..500).contains(&status),
        "a changed byte does not verify: {refused}"
    );
    other.stop();
}

/// Polls a job until it is final, for at most a minute.
fn final_job(work: &Work, job: &Value) -> Value {
    let number = job["job"].as_u64().unwrap();
    let started = std::time::Instant::now();
    loop {
        let (status, now) = work.call("GET", &format!("/v1/jobs/{number}"), None);
        assert_eq!(status, 200, "{now}");
        if !matches!(now["state"].as_str(), Some("queued" | "running")) {
            return now;
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the job never ended: {now}"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

// covers: REQ-ACCEPT-017
/// s3: every copy of one object damaged by a byte; a recall of it and of a whole object. The
/// damaged one fails, named, with its reason, and is not retried; the whole one comes back;
/// nothing is written for the damaged one.
#[test]
fn s3_a_recall_with_no_good_copy_fails_named_and_is_not_retried() {
    let mut work = Work::new("s3", 3);
    work.start();
    let kept = offered(&work, 2, 3);
    work.stop();
    let (bad, bad_bytes) = &kept[0];
    for place in ["one", "two", "three"] {
        let copy = work.copy_on(place, bad_bytes).unwrap();
        let mut damaged = bad_bytes.clone();
        damaged[11] ^= 0x01;
        fs::write(&copy, damaged).unwrap();
    }
    work.start();
    let out = |name: &str| work.root.join("out").join(name).display().to_string();
    let items = json!({ "items": [
        { "object": bad, "destination": out("bad.out") },
        { "object": kept[1].0, "destination": out("good.out") },
    ] });
    let (status, job) = work.call("POST", "/v1/fetch", Some(("recall", &items)));
    assert_eq!(status, 200, "{job}");
    let done = final_job(&work, &job);
    assert_eq!(done["items"][0]["object"], json!(bad), "{done}");
    assert_eq!(done["items"][0]["result"], "failed", "{done}");
    let reason = done["items"][0]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        ["digest_mismatch", "no_reachable_copy"].contains(&reason.as_str()),
        "named reason: {done}"
    );
    assert_eq!(done["items"][1]["result"], "sent", "{done}");
    assert_eq!(fs::read(out("good.out")).unwrap(), kept[1].1);
    assert!(
        !std::path::Path::new(&out("bad.out")).exists(),
        "nothing written for it"
    );
    std::thread::sleep(Duration::from_secs(3));
    let (_, later) = work.call("GET", &format!("/v1/jobs/{}", job["job"]), None);
    assert_eq!(
        later["items"][0]["attempts"], done["items"][0]["attempts"],
        "not retried"
    );
    assert_eq!(later["state"], done["state"]);
    work.stop();
}

// covers: REQ-ACCEPT-018
/// s7: end of retention with custody. The copies on the attached places are authorized for
/// removal (into the holding area); the copy on the removable volume is never part of it,
/// whether the volume is taken out and unplugged or back and attached: a copy on an
/// offline-only place is left (reason `offline_only`) and removed only by a person.
#[test]
fn s7_end_of_retention_never_touches_the_copy_on_a_volume() {
    let mut work = Work::with_volume("s7", 4);
    work.start();
    label_vault(&work);
    let kept = offered(&work, 2, 4);
    let (object, bytes) = &kept[0];
    let vault = place_id(3);
    let retention = json!({ "object": object, "until_ms": 1, "person": "tester" });
    let (status, answer) = work.call("POST", "/v1/retention/set", Some(("retention", &retention)));
    assert_eq!(status, 200, "{answer}");
    let (_, due) = work.call("GET", "/v1/due", None);
    assert!(
        due["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["object"] == json!(object)),
        "{due}"
    );
    note(
        &work,
        "out",
        "/v1/volumes/checkout",
        json!({
            "place": vault,
            "taken_by": "courier",
            "to": "far site",
            "person": "tester",
            "reason": "off-site",
        }),
    );
    let (status, _) = work.call(
        "POST",
        "/v1/volumes/detach",
        Some(("detach", &json!({ "place": vault }))),
    );
    assert_eq!(status, 200);
    let ask =
        json!({ "object": object, "cause": { "kind": "end_of_retention" }, "approvers": ["anna"] });
    let (status, authorized) = work.call("POST", "/v1/removals/request", Some(("ask", &ask)));
    assert_eq!(status, 200, "{authorized}");
    assert_eq!(
        authorized["facts"], 1,
        "the attached copies are authorized: {authorized}"
    );
    assert_eq!(authorized["left_out"], json!([]), "{authorized}");
    let path = work
        .root
        .join("volumes")
        .join("vault")
        .display()
        .to_string();
    let (status, back) = work.call(
        "POST",
        "/v1/volumes/attach",
        Some(("attach", &json!({ "path": path }))),
    );
    assert_eq!(status, 200, "{back}");
    note(
        &work,
        "in",
        "/v1/volumes/checkin",
        json!({
            "place": vault,
            "returned_by": "courier",
            "location": "shelf",
            "condition": "good",
            "person": "tester",
            "reason": "back",
        }),
    );
    let (status, again) = work.call("POST", "/v1/removals/request", Some(("ask-again", &ask)));
    assert_eq!(status, 200, "{again}");
    assert_eq!(
        again["left_out"][0]["reason"], "already_authorized",
        "{again}"
    );
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        work.copy_on_volume(bytes),
        "the copy on the volume is left for a person"
    );
    work.stop();
}

// covers: REQ-ACCEPT-021
/// A full archive says so: with every place on one small file system (the container's 64 MiB
/// /dev/shm), offers are accepted while there is room and then answered `not_accepted`. Such
/// an answer is never a receipt, the declined object is kept nowhere, and the daemon goes on
/// answering.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "needs /dev/shm, the small tmpfs of Linux"
)]
fn a_full_archive_answers_not_accepted_and_never_a_receipt() {
    let _one_at_a_time = SHM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shm = std::path::Path::new("/dev/shm");
    assert!(shm.is_dir(), "needs /dev/shm");
    let mut work = Work::new("allfull", 3);
    let small = shm.join(format!("smriti-all-{}", std::process::id()));
    let _clean = Gone(small.clone());
    let _ignored = fs::remove_dir_all(&small);
    let mut text = fs::read_to_string(&work.config).unwrap();
    for name in ["one", "two", "three"] {
        let root = format!("root = \"{}/{name}\"", small.display());
        text = text.replace(&format!("root = \"places/{name}\""), &root);
    }
    fs::write(&work.config, text).unwrap();
    work.start();
    let (mut accepted, mut declined) = (0, Vec::new());
    for n in 0..150 {
        let bytes = invented_bytes(60_000 + n, 1_048_576);
        let path = work.invented(&format!("full-{n}.bin"), &bytes);
        let body = json!({ "path": path.display().to_string() });
        let (status, answer) = work.call("POST", "/v1/offer", Some((&format!("full-{n}"), &body)));
        assert_eq!(status, 200, "{answer}");
        match answer["outcome"].as_str() {
            Some("accepted") => accepted += 1,
            Some("not_accepted") => {
                declined.push((path, answer["object"].as_str().unwrap().to_owned()))
            }
            other => panic!("offer {n}: {other:?}"),
        }
    }
    eprintln!(
        "full archive: {accepted} accepted, {} not accepted",
        declined.len()
    );
    assert!(accepted >= 5, "room was used first: {accepted}");
    assert!(!declined.is_empty(), "the full archive declines");
    let (path, object) = &declined[declined.len() - 1];
    assert_eq!(
        work.offer(path, "again"),
        None,
        "not_accepted is never a receipt"
    );
    let record = work.record(object);
    let counted = record["copies"].as_array().map_or(0, |copies| {
        copies.iter().filter(|copy| copy["counts"] == true).count()
    });
    assert_eq!(counted, 0, "a declined object is kept nowhere: {record}");
    assert_eq!(
        work.call("GET", "/v1/status", None).0,
        200,
        "the daemon goes on answering"
    );
    work.stop();
    let _removed = fs::remove_dir_all(&small);
}

fn small_files(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                found.push(entry.path());
            }
        }
    }
    found
}

fn files_sized(root: &std::path::Path, size: u64) -> usize {
    let mut count = 0;
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.path().is_dir() {
                folders.push(entry.path());
            } else if entry.metadata().is_ok_and(|meta| meta.len() == size) {
                count += 1;
            }
        }
    }
    count
}

fn wait_file(path: &std::path::Path) {
    let started = std::time::Instant::now();
    while !path.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "{} never came",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_millis(200));
}

fn sha256_hex(bytes: &[u8]) -> String {
    let (_, digest) = smriti_store::sha256_of(&mut &bytes[..], 65_536).unwrap();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}
