//! The `smriti` program run as a person runs it, on invented trees in fresh folders: adopt,
//! status, check, a refused and an allowed removal, the index rebuilt and compared, files
//! added and shown, the configuration verified, and the daemon started and stopped by a signal.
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

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

static NEXT: AtomicU32 = AtomicU32::new(0);

/// A fresh, empty folder under `SMRITI_TEST_ROOT` (default: the system's temporary folder).
fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = base.join(format!(
        "smriti-cli-{label}-{}-{nanos}-{number}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

/// An invented tree: two sources, `groups` groups each, three files a group, each with a
/// manifest beside it. Returns the number of files.
fn invented_tree(root: &Path, groups: u32) -> u32 {
    let mut files = 0;
    for source in ["source-a", "source-b"] {
        for group in 1..=groups {
            let folder = root.join(source).join(format!("group-{group}"));
            fs::create_dir_all(&folder).unwrap();
            for file in 1..=3 {
                let name = format!("item-{file}.dat");
                let body = format!("invented bytes of {source} {group} {file}\n").repeat(file);
                fs::write(folder.join(&name), body).unwrap();
                let manifest = format!("{{\"label\": \"invented {file}\"}}");
                fs::write(folder.join(format!("{name}.manifest.json")), manifest).unwrap();
                files += 1;
            }
        }
    }
    fs::create_dir_all(root.join("_incoming")).unwrap();
    files
}

/// A configuration in `work` with the places (name, site, device) and the copies target.
fn write_config(work: &Path, places: &[(&str, &str, &str)], target: u64) -> PathBuf {
    let mut text = format!(
        "home = \"home\"\nwriter = \"77000000-0000-4000-8000-000000000001\"\n\n\
         [settings]\ncopies_target = {target}\nscan_idle_ms = 1000\n"
    );
    for (n, (name, site, device)) in places.iter().enumerate() {
        text.push_str(&format!(
            "\n[[place]]\nname = \"{name}\"\nroot = \"places/{name}\"\n\
             id = \"70000000-0000-4000-8000-0000000000{n:02}\"\n\
             site = \"{site}\"\ndevice = \"{device}\"\nvolume = \"{device}-1\"\n"
        ));
    }
    let path = work.join("smriti.toml");
    fs::write(&path, text).unwrap();
    path
}

/// Runs `smriti --config <config> <arguments>`.
fn smriti(config: &Path, arguments: &[&str]) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(config)
        .args(arguments)
        .output()
        .unwrap();
    eprintln!(
        "$ smriti {}\n{}{}(exit {:?})",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        output.status.code()
    );
    output
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Two places on two devices at one site, two copies wanted: kept, but no removal has proof.
fn two_places(work: &Path) -> PathBuf {
    write_config(
        work,
        &[("one", "north", "disk-a"), ("two", "north", "disk-b")],
        2,
    )
}

// covers: REQ-CLI-003, REQ-CLI-004, REQ-CLI-005, REQ-CLI-006, REQ-CLI-007
#[test]
fn adopt_then_status_check_a_refused_remove_and_a_matching_rebuild() {
    let work = fresh_folder("flow");
    let files = invented_tree(&work.join("tree"), 2);
    let config = two_places(&work);
    let tree = work.join("tree");

    let adopted = smriti(&config, &["adopt", tree.to_str().unwrap()]);
    assert_eq!(code(&adopted), 0);
    assert!(stdout(&adopted).contains(&format!("{files} files offered")));

    let status = smriti(&config, &["status", "--json"]);
    assert_eq!(code(&status), 0);
    let census = json(&status);
    assert_eq!(census["objects"], u64::from(files));
    assert_eq!(census["copies"]["verified"], u64::from(files) * 2);
    assert_eq!(census["below_target"], 0);
    assert_eq!(census["sites"]["north"], u64::from(files) * 2);
    assert_eq!(census["devices"]["disk-a"], u64::from(files));
    assert!(census["oldest_check"]["object"].is_string());
    assert!(census["risk"]["worst_nines"].is_u64());
    assert_eq!(code(&smriti(&config, &["status"])), 0);

    let check = smriti(&config, &["check", "--json"]);
    assert_eq!(code(&check), 0);
    let report = json(&check);
    assert_eq!(report["census"]["copies"]["damaged"], 0);
    assert_eq!(report["census"]["copies"]["missing"], 0);

    let object = census["oldest_check"]["object"]
        .as_str()
        .unwrap()
        .to_owned();
    let refused = smriti(&config, &["remove", &object, "--place", "one", "--approve"]);
    assert_eq!(code(&refused), 3);
    assert!(stdout(&refused).contains("not removed"));
    let shown = smriti(&config, &["show", &object, "--json"]);
    assert_eq!(code(&shown), 0);
    let view = json(&shown);
    assert_eq!(view["approved_removals"][0], "one");
    for copy in view["copies"].as_array().unwrap() {
        assert_eq!(copy["state"], "verified");
    }

    let rebuilt = smriti(&config, &["rebuild-index"]);
    assert_eq!(code(&rebuilt), 0);
    assert!(stdout(&rebuilt).contains("the same, byte for byte"));
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-006
#[test]
fn a_remove_with_proof_is_carried_out_and_one_without_approve_is_refused() {
    let work = fresh_folder("remove");
    invented_tree(&work.join("tree"), 1);
    let places = [
        ("one", "north", "disk-a"),
        ("two", "north", "disk-b"),
        ("three", "south", "disk-c"),
    ];
    let config = write_config(&work, &places, 3);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );
    let census = json(&smriti(&config, &["status", "--json"]));
    let object = census["risk"]["worst_object"].as_str().unwrap().to_owned();

    let unapproved = smriti(&config, &["remove", &object, "--place", "one"]);
    assert_eq!(code(&unapproved), 2);
    let removed = smriti(&config, &["remove", &object, "--place", "one", "--approve"]);
    assert_eq!(code(&removed), 0);
    assert!(stdout(&removed).contains("removed the copy"));
    let view = json(&smriti(&config, &["show", &object, "--json"]));
    let states: Vec<&str> = view["copies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|copy| copy["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states.iter().filter(|state| **state == "removed").count(),
        1
    );
    // Two copies are left: one more removal would leave too few witnesses.
    let refused = smriti(&config, &["remove", &object, "--place", "two", "--approve"]);
    assert_eq!(code(&refused), 3);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-004, REQ-CLI-008
#[test]
fn added_files_are_kept_shown_by_path_and_checked_with_all() {
    let work = fresh_folder("add");
    let config = two_places(&work);
    let first = work.join("first.txt");
    let second = work.join("second.txt");
    fs::write(&first, "an invented note\n").unwrap();
    fs::write(&second, "another invented note\n").unwrap();
    let added = smriti(
        &config,
        &["add", first.to_str().unwrap(), second.to_str().unwrap()],
    );
    assert_eq!(code(&added), 0);
    assert_eq!(stdout(&added).matches("kept ").count(), 2);

    let shown = smriti(&config, &["show", first.to_str().unwrap()]);
    assert_eq!(code(&shown), 0);
    assert!(stdout(&shown).contains("verified"));

    // --all reads every copy not read within the last scan pause, here a second.
    std::thread::sleep(std::time::Duration::from_millis(1_200));
    let all = json(&smriti(&config, &["check", "--all", "--json"]));
    assert!(all["verified_this_run"].as_u64().unwrap() >= 4, "{all}");
    let missing = smriti(&config, &["show", &"ab".repeat(32)]);
    assert_eq!(code(&missing), 1);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-001, REQ-CLI-002
#[test]
fn init_writes_a_config_that_verifies_and_bad_input_gets_plain_codes() {
    let work = fresh_folder("verify");
    let config = work.join("new.toml");
    let init = smriti(&config, &["init", config.to_str().unwrap()]);
    assert_eq!(code(&init), 0);
    let verified = smriti(&config, &["verify"]);
    assert_eq!(code(&verified), 0);
    assert!(stdout(&verified).contains("config ok: 3 places"));
    // init never writes over a file.
    assert_eq!(
        code(&smriti(&config, &["init", config.to_str().unwrap()])),
        1
    );

    let twice = write_config(&work, &[("one", "north", "a"), ("one", "south", "b")], 2);
    let refused = smriti(&twice, &["verify"]);
    assert_eq!(code(&refused), 1);
    assert!(String::from_utf8_lossy(&refused.stderr).contains("given twice"));
    assert_eq!(code(&smriti(&twice, &["frobnicate"])), 2);
    assert_eq!(code(&smriti(&work.join("absent.toml"), &["status"])), 1);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-009
#[cfg(unix)]
#[test]
fn the_daemon_starts_and_stops_cleanly_on_sigterm() {
    use std::io::{BufRead, BufReader, Read};
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let work = fresh_folder("daemon");
    invented_tree(&work.join("tree"), 1);
    let config = two_places(&work);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );

    let mut child = Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(&config)
        .arg("run")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    eprintln!("{first}");
    assert!(first.starts_with("smriti running"), "{first}");
    assert!(work.join("home").join("lock").exists());
    let signal = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signal.success());
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the daemon did not stop"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    eprintln!("{rest}");
    assert!(status.success(), "{status:?}");
    assert!(rest.contains("stopped cleanly"), "{rest}");
    assert!(!work.join("home").join("lock").exists());
    let rebuilt = smriti(&config, &["rebuild-index"]);
    assert_eq!(code(&rebuilt), 0);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-015
#[cfg(unix)]
#[test]
fn with_an_api_table_the_daemon_serves_the_control_api() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let work = fresh_folder("serve");
    let config = two_places(&work);
    let token = "t".repeat(40);
    fs::write(work.join("api.token"), format!("{token}\n")).unwrap();
    fs::set_permissions(work.join("api.token"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::create_dir_all(work.join("in")).unwrap();
    let mut text = fs::read_to_string(&config).unwrap();
    text.push_str(
        "\n[api]\nsocket = \"api.sock\"\ntoken_file = \"api.token\"\noffer_roots = [\"in\"]\n",
    );
    fs::write(&config, text).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(&config)
        .arg("run")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let mut first = String::new();
    reader.read_line(&mut first).unwrap();
    assert!(
        first.starts_with("smriti serving the control API"),
        "{first}"
    );
    let socket = work.join("api.sock");
    let started = Instant::now();
    while !socket.exists() {
        assert!(started.elapsed() < Duration::from_secs(30), "no socket");
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut stream = UnixStream::connect(&socket).unwrap();
    let request = format!(
        "GET /v1/status HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("\"api_version\":\"1\""), "{answer}");
    let signal = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(signal.success());
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "did not stop");
        std::thread::sleep(Duration::from_millis(50));
    };
    let mut rest = String::new();
    reader.read_to_string(&mut rest).unwrap();
    assert!(status.success(), "{status:?}");
    assert!(rest.contains("stopped cleanly"), "{rest}");
    assert!(!work.join("home").join("lock").exists());
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-010
#[test]
fn each_error_class_exits_with_its_own_code() {
    let work = fresh_folder("codes");
    invented_tree(&work.join("tree"), 1);
    let config = two_places(&work);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );
    // 2: usage.
    assert_eq!(code(&smriti(&config, &["frobnicate"])), 2);
    // 1: the configuration cannot be read.
    assert_eq!(code(&smriti(&work.join("absent.toml"), &["status"])), 1);
    // 11: another program holds the home.
    fs::write(work.join("home").join("lock"), "1\n").unwrap();
    let busy = smriti(&config, &["check"]);
    assert_eq!(code(&busy), 11);
    assert!(String::from_utf8_lossy(&busy.stderr).contains("remove"));
    fs::remove_file(work.join("home").join("lock")).unwrap();
    // 7: a place folder that is another place.
    let text = fs::read_to_string(&config).unwrap();
    let other = work.join("other.toml");
    fs::write(&other, text.replace("0000000000", "0000000099")).unwrap();
    assert_eq!(code(&smriti(&other, &["check"])), 7);
    // 6: settings the core refuses.
    let bad = work.join("bad.toml");
    fs::write(&bad, text.replace("copies_target = 2", "copies_target = 0")).unwrap();
    assert_eq!(code(&smriti(&bad, &["verify"])), 6);
    assert_eq!(code(&smriti(&bad, &["check"])), 6);
    // 8: the home folder cannot be made.
    let blocked = work.join("blocked.toml");
    fs::write(work.join("a-file"), "invented").unwrap();
    fs::write(
        &blocked,
        text.replace("home = \"home\"", "home = \"a-file/home\""),
    )
    .unwrap();
    assert_eq!(code(&smriti(&blocked, &["check"])), 8);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-012
#[test]
fn the_same_archive_gives_the_same_output_bytes() {
    let work = fresh_folder("same");
    invented_tree(&work.join("tree"), 2);
    let config = two_places(&work);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );
    for arguments in [
        &["status"][..],
        &["status", "--json"][..],
        &["rebuild-index"][..],
    ] {
        let first = smriti(&config, arguments);
        let second = smriti(&config, arguments);
        assert_eq!(first.stdout, second.stdout, "{arguments:?}");
    }
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-013
#[cfg(target_os = "linux")]
#[test]
fn a_lock_left_by_a_dead_process_of_this_host_is_taken_over() {
    let work = fresh_folder("lock");
    invented_tree(&work.join("tree"), 1);
    let config = two_places(&work);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );
    let host = fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    let host = host.trim();
    let lock = work.join("home").join("lock");
    // A live process of this host holds it: the home is in use.
    fs::write(&lock, format!("host={host} pid={}\n", std::process::id())).unwrap();
    assert_eq!(code(&smriti(&config, &["check"])), 11);
    // Another host holds it: in use, whatever its pid.
    fs::write(&lock, "host=another-invented-host pid=1\n").unwrap();
    assert_eq!(code(&smriti(&config, &["check"])), 11);
    // A process of this host that has ended: taken over, and said so.
    let mut ended = Command::new("true").spawn().unwrap();
    let pid = ended.id();
    ended.wait().unwrap();
    fs::write(&lock, format!("host={host} pid={pid}\n")).unwrap();
    let taken = smriti(&config, &["check"]);
    assert_eq!(code(&taken), 0);
    assert!(String::from_utf8_lossy(&taken.stderr).contains("took over the lock"));
    assert!(!lock.exists());
    fs::remove_dir_all(&work).unwrap();
}

/// Every file below `root` whose name ends with `suffix`, sorted; walked with a list.
fn files_below(root: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.to_string_lossy().ends_with(suffix) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Copies a folder tree, with a list instead of recursion.
fn copy_tree(from: &Path, to: &Path) {
    let mut folders = vec![(from.to_path_buf(), to.to_path_buf())];
    while let Some((source, target)) = folders.pop() {
        fs::create_dir_all(&target).unwrap();
        for entry in fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            let into = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                folders.push((entry.path(), into));
            } else {
                fs::copy(entry.path(), into).unwrap();
            }
        }
    }
}

/// An archive at two places whose journals lost one record everywhere (a gap), and a copy of
/// one place taken before: (config, the copy).
fn archive_with_a_gap(work: &Path) -> (PathBuf, PathBuf) {
    invented_tree(&work.join("tree"), 2);
    let config = two_places(work);
    let tree = work.join("tree");
    assert_eq!(
        code(&smriti(&config, &["adopt", tree.to_str().unwrap()])),
        0
    );
    for n in 0..3 {
        let file = work.join(format!("note-{n}.txt"));
        fs::write(&file, format!("an invented note {n}\n")).unwrap();
        assert_eq!(code(&smriti(&config, &["add", file.to_str().unwrap()])), 0);
    }
    let old_disk = work.join("old-disk");
    copy_tree(&work.join("places").join("one"), &old_disk);
    let one = files_below(&work.join("places").join("one").join("journal"), ".rec");
    assert!(one.len() >= 3, "{one:?}");
    let middle = one[one.len() / 2]
        .strip_prefix(work.join("places").join("one"))
        .unwrap();
    for place in ["one", "two"] {
        fs::remove_file(work.join("places").join(place).join(middle)).unwrap();
    }
    (config, old_disk)
}

// covers: REQ-CLI-011
#[test]
fn a_gap_is_listed_shown_refused_a_wrong_choice_and_restored_from_an_old_disk() {
    let work = fresh_folder("conflict");
    let (config, old_disk) = archive_with_a_gap(&work);
    let stopped = smriti(&config, &["check"]);
    assert_eq!(code(&stopped), 9);
    assert!(String::from_utf8_lossy(&stopped.stderr).contains("smriti conflicts"));

    let listed = json(&smriti(&config, &["conflicts", "--json"]));
    let conflicts = listed.as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["kind"], "Gap");
    assert_eq!(conflicts[0]["recommended"], "--new-writer");
    let id = conflicts[0]["id"].as_str().unwrap().to_owned();
    assert_eq!(code(&smriti(&config, &["conflicts"])), 0);
    let shown = smriti(&config, &["conflicts", "show", &id]);
    assert_eq!(code(&shown), 0);
    assert!(stdout(&shown).contains("--restore-from"));

    let wrong = smriti(
        &config,
        &["resolve", &id, "--keep", "one", "--by", "a keeper"],
    );
    assert_eq!(code(&wrong), 12);
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("--new-writer --by <name>"));
    let unknown = smriti(
        &config,
        &["resolve", "c000000000000", "--defer", "--by", "a keeper"],
    );
    assert_eq!(code(&unknown), 13);
    let old = old_disk.to_str().unwrap();
    let preview = smriti(
        &config,
        &["resolve", &id, "--restore-from", old, "--preview"],
    );
    assert_eq!(code(&preview), 0);
    assert!(stdout(&preview).contains("preview of restore-from-place"));

    let decide = [
        "resolve",
        &id,
        "--restore-from",
        old,
        "--by",
        "a keeper",
        "--note",
        "the old disk still had it",
        "--at",
        "1800000500000",
    ];
    let resolved = smriti(&config, &decide);
    assert_eq!(code(&resolved), 0);
    assert!(stdout(&resolved).contains("resolved"));
    let again = smriti(&config, &decide);
    assert_eq!(code(&again), 0);
    assert!(stdout(&again).contains("nothing done again"));
    assert!(stdout(&smriti(&config, &["conflicts"])).contains("no conflicts"));
    assert_eq!(code(&smriti(&config, &["check"])), 0);
    assert_eq!(code(&smriti(&config, &["rebuild-index"])), 0);
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-CLI-014
#[test]
fn the_short_name_help_version_and_completions_behave_as_established_tools_do() {
    let run = |program: &str, words: &[&str]| {
        Command::new(program)
            .args(words)
            .env("NO_COLOR", "1")
            .output()
            .unwrap()
    };
    let short = env!("CARGO_BIN_EXE_smr");
    let long = env!("CARGO_BIN_EXE_smriti");
    let help = run(short, &["--help"]);
    assert_eq!(code(&help), 0);
    let text = String::from_utf8_lossy(&help.stdout);
    assert!(text.contains("Usage: smr"), "{text}");
    assert!(text.contains("Exit codes"), "{text}");
    assert!(!text.contains('\u{1b}'), "no colour with NO_COLOR");
    let sub = run(long, &["resolve", "--help"]);
    assert_eq!(code(&sub), 0);
    assert!(String::from_utf8_lossy(&sub.stdout).contains("--restore-from"));
    assert_eq!(code(&run(long, &["help", "check"])), 0);
    let version = run(short, &["--version"]);
    assert_eq!(code(&version), 0);
    assert!(String::from_utf8_lossy(&version.stdout).contains(env!("CARGO_PKG_VERSION")));
    let typo = run(long, &["statsu"]);
    assert_eq!(code(&typo), 2);
    assert!(
        String::from_utf8_lossy(&typo.stderr).contains("status"),
        "a suggestion"
    );
    let bash = run(short, &["completions", "bash"]);
    assert_eq!(code(&bash), 0);
    assert!(String::from_utf8_lossy(&bash.stdout).contains("smr"));
}

// covers: REQ-CLI-016
#[cfg(target_os = "linux")]
#[test]
fn an_adopt_onto_full_places_exits_with_problems_names_the_place_and_a_second_run_finishes() {
    use std::io::Write;
    let shm = Path::new("/dev/shm");
    assert!(shm.is_dir(), "needs /dev/shm");
    let work = fresh_folder("adopt-full");
    let tree = work.join("tree");
    invented_tree(&tree, 200);
    let base = shm.join(format!("smriti-cli-full-{}", std::process::id()));
    struct Gone(std::path::PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _gone = fs::remove_dir_all(&self.0);
        }
    }
    let _clean = Gone(base.clone());
    let _gone = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let config = two_places(&work);
    let text = fs::read_to_string(&config).unwrap();
    let text = text.replace(
        "root = \"places/",
        &format!("root = \"{}/places/", base.display()),
    );
    fs::write(&config, text).unwrap();
    // Both places on one file system with 256 KiB left (the home elsewhere).
    let filler = base.join("filler");
    let mut file = fs::File::create(&filler).unwrap();
    let chunk = vec![0_u8; 65_536];
    let mut written: u64 = 0;
    while file.write_all(&chunk).is_ok() {
        written += 65_536;
    }
    drop(file);
    fs::File::options()
        .write(true)
        .open(&filler)
        .unwrap()
        .set_len(written.saturating_sub(262_144))
        .unwrap();
    let full = smriti(&config, &["adopt", tree.to_str().unwrap()]);
    assert_ne!(
        code(&full),
        0,
        "an adopt that could not keep everything does not say done"
    );
    assert!(
        stdout(&full).contains("writes given up at place"),
        "it names the place"
    );
    fs::remove_file(&filler).unwrap();
    let again = smriti(&config, &["adopt", tree.to_str().unwrap()]);
    assert_eq!(
        code(&again),
        0,
        "a second run after space is freed finishes the rest"
    );
    let _gone = fs::remove_dir_all(&base);
    fs::remove_dir_all(&work).unwrap();
}
