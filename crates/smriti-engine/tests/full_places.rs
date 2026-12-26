//! Every place full with copies still waiting: the engine comes to rest (run_until_idle
//! returns and the archive's own work does not turn without progress), and once space is
//! free again the waiting copies are made without a restart. Linux only: the places lie on
//! the small tmpfs /dev/shm.
#![cfg(target_os = "linux")]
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

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use smriti_core::{Answer, DomainLevel, ObjectId, TimeMs, valid_count};
use smriti_engine::{Engine, EngineConfig, HostClock, Offer, SystemHostClock};
use smriti_layout::native::manifest::ObjectManifest;
use smriti_store::sha256_bytes;
use support::*;

/// Removes a folder when dropped, a failing test included, so the next test finds room.
struct Gone(std::path::PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _gone = fs::remove_dir_all(&self.0);
    }
}

/// The tests here share the small /dev/shm: one at a time.
static SHM: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The repair scan's pause in this test (the default is an hour).
const SCAN_PAUSE_MS: u64 = 3_000;

/// Writes a filler file until the file system refuses, then gives `room` bytes back.
fn fill_leaving(folder: &Path, room: u64) -> std::path::PathBuf {
    let path = folder.join("filler");
    let mut file = File::create(&path).unwrap();
    let chunk = vec![0x5a_u8; 1_048_576];
    let mut written: u64 = 0;
    while file.write_all(&chunk).is_ok() {
        written += chunk.len() as u64;
    }
    let _flushed = file.sync_all();
    drop(file);
    let keep = written.saturating_sub(room);
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(keep)
        .unwrap();
    path
}

/// This process's CPU time in ticks (user and system), from /proc.
fn cpu_ticks() -> u64 {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<&str> = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap()
}

/// Runs the engine as the daemon does for `span`: run until idle, sleep until its next deadline
/// (between 20 ms and 1 s). The rounds and the archive steps taken meanwhile.
fn run_like_the_daemon(engine: &mut Engine, span: Duration) -> (u64, u64) {
    let started = Instant::now();
    let steps_before = engine.report().steps;
    let mut rounds = 0;
    while started.elapsed() < span {
        engine.run_until_idle().unwrap();
        rounds += 1;
        let now = SystemHostClock::new().now_ms();
        let sleep = engine
            .next_deadline()
            .map_or(1_000, |deadline| deadline.0.saturating_sub(now))
            .clamp(20, 1_000);
        std::thread::sleep(Duration::from_millis(sleep));
    }
    (rounds, engine.report().steps - steps_before)
}

fn whole(engine: &Engine, object: ObjectId) -> u64 {
    let record = engine.record(object).unwrap().unwrap();
    let places = engine.index().places();
    let now = TimeMs(SystemHostClock::new().now_ms());
    valid_count(&record, places, DomainLevel::Device, now)
}

// covers: REQ-WORK-005
#[test]
fn every_place_full_the_engine_rests_and_the_waiting_copies_are_made_once_space_is_free() {
    let _one_at_a_time = SHM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let shm = Path::new("/dev/shm");
    assert!(shm.is_dir(), "needs /dev/shm");
    let base = shm.join(format!("smriti-full-{}", std::process::id()));
    let _clean = Gone(base.clone());
    let _gone = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let work = fresh_folder("full-places");
    let mut config: EngineConfig = three_places(&base);
    config.home = work.join("home");
    // The repair scan's pause: while every place is full, each pass tries every waiting copy
    // once (answered Full at once) and gives it up until the next pass.
    config.settings.scan_idle_ms = SCAN_PAUSE_MS;
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    // Room for 24 MiB: twelve objects of 1 MiB want 36 MiB of copies, so copies wait.
    let filler = fill_leaving(&base, 24 * 1_048_576);
    let incoming = work.join("incoming");
    fs::create_dir_all(&incoming).unwrap();
    let mut objects = Vec::new();
    for n in 0..12_u64 {
        let mut bytes = vec![0_u8; 1_048_576];
        bytes[..8].copy_from_slice(&n.to_le_bytes());
        bytes[8..16].copy_from_slice(&0x1234_5678_u64.wrapping_mul(n + 1).to_le_bytes());
        let path = incoming.join(format!("f-{n}"));
        fs::write(&path, &bytes).unwrap();
        let id = sha256_bytes(&bytes);
        let manifest = ObjectManifest {
            id: smriti_layout::ObjectId(id),
            size: bytes.len() as u64,
            origin: "incoming".to_owned(),
            names: vec![format!("lots/f-{n}")],
            ..ObjectManifest::default()
        };
        let answer = engine.offer(Offer { path, manifest }).unwrap();
        if answer == Answer::Taken {
            objects.push(ObjectId(id));
        }
    }
    // run_until_idle comes back: it does not turn for ever while every place is full.
    let started = Instant::now();
    engine.run_until_idle().unwrap();
    let first_rest = started.elapsed();
    let waiting: Vec<u64> = objects
        .iter()
        .map(|object| whole(&engine, *object))
        .collect();
    eprintln!(
        "accepted {}; copies each {waiting:?}; first rest after {first_rest:?}",
        objects.len()
    );
    assert!(
        objects.len() >= 6,
        "work accepted before the places filled: {}",
        objects.len()
    );
    assert!(
        waiting.iter().any(|copies| *copies < 3),
        "copies wait for room: {waiting:?}"
    );
    // A minute as the daemon runs it: the archive rests (few steps, little CPU).
    let (cpu_before, span) = (cpu_ticks(), Duration::from_secs(60));
    let (rounds, steps) = run_like_the_daemon(&mut engine, span);
    let cpu = cpu_ticks() - cpu_before;
    eprintln!("a minute full: {rounds} rounds, {steps} archive steps, {cpu} cpu ticks (1/100 s)");
    eprintln!("last failures: {:?}", engine.report().recent_failures);
    // Bounded by the scan's pause: at most a few steps per waiting copy per pass, and the
    // process mostly idle (under a tenth of one CPU).
    let waiting_copies: u64 = waiting
        .iter()
        .map(|copies| 3_u64.saturating_sub(*copies))
        .sum();
    let passes = span.as_millis() as u64 / SCAN_PAUSE_MS + 2;
    assert!(
        steps <= passes * waiting_copies * 5,
        "{steps} steps for {passes} passes of {waiting_copies} waiting copies"
    );
    assert!(cpu < 600, "{cpu} ticks in a minute");
    // Free space again: the waiting copies are made, without a restart.
    fs::remove_file(&filler).unwrap();
    let started = Instant::now();
    loop {
        let (_, _) = run_like_the_daemon(&mut engine, Duration::from_secs(2));
        let copies: Vec<u64> = objects
            .iter()
            .map(|object| whole(&engine, *object))
            .collect();
        if copies.iter().all(|copies| *copies >= 3) {
            eprintln!(
                "all copies made {:?} after space was freed",
                started.elapsed()
            );
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "copies still waiting: {copies:?}"
        );
    }
    engine.close().unwrap();
    let _gone = fs::remove_dir_all(&base);
    let _gone = fs::remove_dir_all(&work);
}

// covers: REQ-WORK-005
#[test]
fn with_the_home_and_every_place_on_one_full_file_system_an_adopt_returns_and_work_resumes() {
    let _one_at_a_time = SHM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    use smriti_layout::generator::{InventedChecker, generate_tree, invented_config};
    let base = Path::new("/dev/shm").join(format!("smriti-home-full-{}", std::process::id()));
    let _clean = Gone(base.clone());
    let _gone = fs::remove_dir_all(&base);
    fs::create_dir_all(&base).unwrap();
    let root = base.join("tree");
    fs::create_dir_all(&root).unwrap();
    let summary = generate_tree(&root, &plain(11, 3_000)).unwrap();
    let mut config = three_places(&base);
    config.home = base.join("home");
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let filler = fill_leaving(&base, 2 * 1_048_576);
    let (cpu_before, started) = (cpu_ticks(), Instant::now());
    let adopted = engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let (took, cpu) = (started.elapsed(), cpu_ticks() - cpu_before);
    eprintln!(
        "adopt of {} files, everything full: offered {}, held back {}, {took:?}, {cpu} cpu ticks",
        summary.files, adopted.offered, adopted.held_back
    );
    assert!(
        took < Duration::from_secs(120),
        "the adopt came back: {took:?}"
    );
    // The adopt is busy while it walks and hashes the tree (that is its work); what must not
    // happen is that it never comes back, as it did before the journal's back-off.
    let _ = cpu;
    // While the record waits, a new offer and a person's hold are answered at once and typed;
    // the offer brings no receipt.
    let work = fresh_folder("home-full-offer");
    let path = work.join("late.bin");
    fs::write(&path, b"an object offered while the journal waits").unwrap();
    let id = sha256_bytes(b"an object offered while the journal waits");
    let manifest = ObjectManifest {
        id: smriti_layout::ObjectId(id),
        size: 42,
        origin: "incoming".to_owned(),
        names: vec!["late.bin".to_owned()],
        ..ObjectManifest::default()
    };
    let accepted = engine.report().accepted;
    let started = Instant::now();
    let answer = engine.offer(Offer { path, manifest }).unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the offer was answered at once: {answer:?}"
    );
    assert_eq!(
        engine.report().accepted,
        accepted,
        "no receipt while the journal waits"
    );
    let first = engine.index().objects().next();
    if let Some(object) = first {
        let started = Instant::now();
        let held = engine
            .decide(smriti_core::Decision::Hold { object })
            .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the hold was answered at once: {held:?}"
        );
    }
    let _gone = fs::remove_dir_all(&work);
    // Space comes back: the journal record waiting out its back-off is written, without a restart.
    let committed = engine.report().committed;
    fs::remove_file(&filler).unwrap();
    let started = Instant::now();
    while engine.report().committed == committed {
        let _ = run_like_the_daemon(&mut engine, Duration::from_secs(2));
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "the journal never went on"
        );
    }
    eprintln!(
        "journal went on {:?} after space was freed",
        started.elapsed()
    );
    engine.close().unwrap();
    let _gone = fs::remove_dir_all(&base);
}
