//! `smriti seal-key` run as a person runs it: a key made, escrowed under a passphrase given in
//! an environment variable, restored from standard input, checked; a sealed place opened only
//! with its bundle; the key ledger shown; the passphrase never in any output.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    missing_docs,
    unused_results
)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

const PASSPHRASE: &str = "invented escrow phrase";
const PASSPHRASE_VARIABLE: &str = "SMRITI_TEST_ESCROW_PASSPHRASE";

fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let path = base.join(format!("smriti-cli-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

/// Two places; the first sealed with `keys/one.key`, and its bundle named when `escrow`.
fn write_config(work: &Path, escrow: bool) -> PathBuf {
    let mut text = String::from(
        "home = \"home\"\nwriter = \"77000000-0000-4000-8000-000000000001\"\n\n\
         [settings]\ncopies_target = 2\nscan_idle_ms = 1000\n",
    );
    for (n, name) in ["one", "two"].iter().enumerate() {
        text.push_str(&format!(
            "\n[[place]]\nname = \"{name}\"\nroot = \"places/{name}\"\n\
             id = \"70000000-0000-4000-8000-0000000000{n:02}\"\n\
             site = \"north\"\ndevice = \"disk-{name}\"\nvolume = \"disk-{name}-1\"\n"
        ));
        if n == 0 {
            text.push_str("seal_key = \"keys/one.key\"\n");
            if escrow {
                text.push_str("seal_escrow = \"keys/one.escrow\"\n");
            }
        }
    }
    let path = work.join("smriti.toml");
    fs::write(&path, text).unwrap();
    path
}

/// Runs `smriti --config <config> <arguments>` with `stdin` on standard input and the
/// passphrase variable set.
fn smriti(config: &Path, arguments: &[&str], stdin: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(config)
        .args(arguments)
        .env(PASSPHRASE_VARIABLE, PASSPHRASE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    eprintln!(
        "$ smriti {}\n{}{}(exit {:?})",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        output.status.code()
    );
    let all = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!all.contains(PASSPHRASE), "the passphrase is never printed");
    output
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

// covers: REQ-CLI-017
#[test]
fn a_key_is_made_escrowed_restored_checked_and_its_events_are_in_the_ledger() {
    let work = fresh_folder("seal-keys");
    let group = work.join("tree/source-a/group-1");
    fs::create_dir_all(&group).unwrap();
    fs::write(group.join("item-1.dat"), "invented bytes\n").unwrap();
    fs::write(
        group.join("item-1.dat.manifest.json"),
        "{\"label\": \"one\"}",
    )
    .unwrap();
    fs::create_dir_all(work.join("tree/_incoming")).unwrap();
    fs::create_dir_all(work.join("keys")).unwrap();
    let config = write_config(&work, false);
    let tree = work.join("tree");
    let tree = tree.to_str().unwrap();
    let key = work.join("keys/one.key");
    let bundle = work.join("keys/one.escrow");
    let (key_arg, bundle_arg) = (key.to_str().unwrap(), bundle.to_str().unwrap());

    assert_eq!(code(&smriti(&config, &["seal-key", "new", key_arg], "")), 0);
    assert_eq!(code(&smriti(&config, &["seal-key", "new", key_arg], "")), 8);
    // A sealed place without its bundle does not open.
    let refused = smriti(&config, &["adopt", tree], "");
    assert_eq!(code(&refused), 7);
    assert!(stderr(&refused).contains("escrow_missing"));

    let escrow = ["seal-key", "escrow", key_arg, bundle_arg];
    let with_env = [&escrow[..], &["--passphrase-env", PASSPHRASE_VARIABLE]].concat();
    assert_eq!(code(&smriti(&config, &with_env, "")), 0);
    let config = write_config(&work, true);
    // New copies are sealed with the home's data keys: the archive's own key comes first.
    let refused = smriti(&config, &["adopt", tree], "");
    assert_eq!(code(&refused), 22);
    assert!(stderr(&refused).contains("tenant_key_missing"));
    let archive = ["seal-key", "tenant", "new", "archive"];
    assert_eq!(code(&smriti(&config, &archive, "")), 0);
    let refused = smriti(&config, &["adopt", tree], "");
    assert!(stderr(&refused).contains("escrow_missing"));
    let archive_bundle = work.join("keys/archive.escrow");
    let archive_escrow = ["seal-key", "tenant", "escrow", "archive"];
    let archive_escrow = [
        &archive_escrow[..],
        &[
            archive_bundle.to_str().unwrap(),
            "--passphrase-env",
            PASSPHRASE_VARIABLE,
        ],
    ]
    .concat();
    assert_eq!(code(&smriti(&config, &archive_escrow, "")), 0);
    assert_eq!(code(&smriti(&config, &["adopt", tree], "")), 0);

    // Restored from standard input: the same key file, never over a file.
    let again = work.join("keys/again.key");
    let restore = ["seal-key", "restore", bundle_arg, again.to_str().unwrap()];
    let line = format!("{PASSPHRASE}\n");
    assert_eq!(code(&smriti(&config, &restore, &line)), 0);
    assert_eq!(fs::read(&again).unwrap(), fs::read(&key).unwrap());
    assert_eq!(code(&smriti(&config, &restore, &line)), 8);

    let check = ["seal-key", "check", key_arg, bundle_arg];
    assert_eq!(code(&smriti(&config, &check, &line)), 0);
    let wrong = smriti(&config, &check, "another invented phrase\n");
    assert_eq!(code(&wrong), 22);
    assert!(stderr(&wrong).contains("wrong_passphrase"));
    assert!(!stderr(&wrong).contains("another invented phrase"));

    let ledger = smriti(&config, &["seal-key", "ledger", "--json"], "");
    assert_eq!(code(&ledger), 0);
    let lines: Value = serde_json::from_slice(&ledger.stdout).unwrap();
    let all: Vec<&Value> = lines.as_array().unwrap().iter().collect();
    assert!(
        all.iter()
            .any(|line| line["event"] == "shelf-place" && line["place"] == "one")
    );
    let kept: Vec<&&Value> = all
        .iter()
        .filter(|line| line["event"] != "shelf-place" && line["event"] != "places-tracked")
        .collect();
    let events: Vec<&str> = kept
        .iter()
        .map(|line| line["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        events,
        [
            "created",
            "escrowed",
            "tenant-key-created",
            "escrowed",
            "sealed"
        ]
    );
    assert_eq!(kept[2]["tenant"], "archive");
    assert_eq!(kept[4]["place"], "one");
    fs::remove_dir_all(&work).unwrap();
}

/// Two places, the first sealed with the home's data keys (`sealed = true`).
fn write_sealed_config(work: &Path) -> PathBuf {
    let path = write_config(work, false);
    let text = fs::read_to_string(&path).unwrap();
    let text = text.replace("seal_key = \"keys/one.key\"\n", "sealed = true\n");
    fs::write(&path, text).unwrap();
    path
}

// covers: REQ-CLI-019
#[test]
fn tenant_keys_are_made_escrowed_rewrapped_and_shredding_needs_approval() {
    let work = fresh_folder("tenant-keys");
    let group = work.join("tree/source-a/group-1");
    fs::create_dir_all(&group).unwrap();
    fs::write(group.join("item-1.dat"), "invented bytes for a tenant\n").unwrap();
    fs::write(
        group.join("item-1.dat.manifest.json"),
        "{\"label\": \"one\"}",
    )
    .unwrap();
    fs::create_dir_all(work.join("tree/_incoming")).unwrap();
    fs::create_dir_all(work.join("keys")).unwrap();
    let config = write_sealed_config(&work);
    let tree = work.join("tree");
    let escrow = |name: &str, n: u32| {
        let bundle = work.join(format!("keys/{name}-{n}.escrow"));
        let arguments = [
            "seal-key",
            "tenant",
            "escrow",
            name,
            bundle.to_str().unwrap(),
            "--passphrase-env",
            PASSPHRASE_VARIABLE,
        ];
        code(&smriti(&config, &arguments, ""))
    };
    assert_eq!(
        code(&smriti(
            &config,
            &["seal-key", "tenant", "new", "Bad Name"],
            ""
        )),
        2
    );
    assert_eq!(escrow("archive", 1), 22, "no key to escrow yet");
    assert_eq!(
        code(&smriti(
            &config,
            &["seal-key", "tenant", "new", "archive"],
            ""
        )),
        0
    );
    assert_eq!(escrow("archive", 1), 0);
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()], "")),
        0
    );
    let raw = fs::read_dir(work.join("places/one")).unwrap().count();
    assert!(raw > 0);

    assert_eq!(
        code(&smriti(
            &config,
            &["seal-key", "tenant", "new", "archive"],
            ""
        )),
        0
    );
    let rewrap = ["seal-key", "tenant", "rewrap", "archive"];
    let refused = smriti(&config, &rewrap, "");
    assert_eq!(code(&refused), 22);
    assert!(stderr(&refused).contains("escrow_missing"));
    assert_eq!(escrow("archive", 2), 0);
    let done = smriti(&config, &rewrap, "");
    assert_eq!(code(&done), 0);
    assert!(String::from_utf8_lossy(&done.stdout).contains("1 keys retired"));
    let listed = smriti(&config, &["seal-key", "tenant", "list"], "");
    let listed = String::from_utf8_lossy(&listed.stdout).to_string();
    assert!(listed.contains("current escrowed") && listed.contains("escrowed retired"));
    assert_eq!(
        code(&smriti(&config, &["check"], "")),
        0,
        "copies read after the rewrap"
    );

    // The home's data keys lost: rebuilt from the key shelves and the escrow alone.
    assert!(
        work.join("places/two/keys").is_dir(),
        "an unsealed place keeps a shelf too"
    );
    fs::remove_dir_all(work.join("home/data-keys")).unwrap();
    let bundle = work.join("keys/archive-2.escrow");
    let recover = [
        "seal-key",
        "recover",
        "archive",
        bundle.to_str().unwrap(),
        "--passphrase-env",
        PASSPHRASE_VARIABLE,
    ];
    let recovered = smriti(&config, &recover, "");
    assert_eq!(code(&recovered), 0);
    assert!(String::from_utf8_lossy(&recovered.stdout).contains("2 data keys written"));
    assert_eq!(
        code(&smriti(&config, &["check"], "")),
        0,
        "copies read after recovery"
    );
    assert_eq!(code(&smriti(&config, &["seal-key", "shelve"], "")), 0);

    let item = group.join("item-1.dat");
    let item = item.to_str().unwrap();
    let unapproved = smriti(&config, &["seal-key", "shred", "--object", item], "");
    assert_eq!(code(&unapproved), 2);
    assert!(stderr(&unapproved).contains("--approve"));
    let held = smriti(
        &config,
        &["seal-key", "shred", "--object", item, "--approve"],
        "",
    );
    assert_eq!(code(&held), 22);
    assert!(stderr(&held).contains("object_still_held"));
    let kept = smriti(
        &config,
        &["seal-key", "shred", "--tenant", "archive", "--approve"],
        "",
    );
    assert_eq!(code(&kept), 22);
    assert!(stderr(&kept).contains("archive_key_kept"));
    fs::remove_dir_all(&work).unwrap();
}
