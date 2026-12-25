//! Rebuilding the index of a large adopted archive from the places' files. The tree is
//! generated here; filling the archive and rebuilding its index each run in a child process
//! (this test binary again, one ignored test), so the peak resident memory measured (`VmHWM` on
//! Linux) is that work's alone, test harness included. With `SMRITI_TIME_TOOL=/usr/bin/time`
//! the rebuild child runs under `time -v` as well.
//!
//! `cargo test --release -p smriti-engine --test large -- --ignored --nocapture rebuild_100k`
//! runs `SMRITI_LARGE_FILES` files (default 100,000) at `SMRITI_LARGE_PLACES` places (default 2).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::too_many_lines,
    missing_docs,
    unused_results
)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use smriti_core::SettingsDraft;
use smriti_engine::{Engine, EngineConfig, PlaceSpec, SystemHostClock, rebuild_index};
use smriti_layout::generator::{InventedChecker, TreeSpec, generate_tree, invented_config};
use support::*;

fn peak_rss_kib() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
        .unwrap_or(0)
}

/// `SMRITI_LARGE_PLACES` places (default 2), each at its own site on its own device; one copy
/// wanted at each.
fn large_places(work: &Path) -> EngineConfig {
    let count: u8 = std::env::var("SMRITI_LARGE_PLACES").map_or(2, |text| text.parse().unwrap());
    let spec = |n: u8| {
        PlaceSpec::new(
            work.join(format!("place-{n}")),
            place(n),
            nodes(n.into(), n.into()),
        )
    };
    let mut settings = SettingsDraft::new(writer());
    settings.copies_target = u64::from(count);
    EngineConfig {
        home: work.join("home"),
        settings,
        places: (1..=count).map(spec).collect(),
    }
}

/// The child: fills the archive from the tree, or rebuilds its index, and writes what it
/// measured to `SMRITI_CHILD_REPORT`. Does nothing when run without `SMRITI_CHILD_MODE`.
#[test]
#[ignore = "run by the parent test in a child process"]
fn child_fill_or_rebuild() {
    let Ok(mode) = std::env::var("SMRITI_CHILD_MODE") else {
        return;
    };
    let work = PathBuf::from(std::env::var_os("SMRITI_CHILD_WORK").unwrap());
    let report = PathBuf::from(std::env::var_os("SMRITI_CHILD_REPORT").unwrap());
    let config = large_places(&work);
    let started = Instant::now();
    let line = if mode == "fill" {
        let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
        let adopted = engine
            .adopt_tree(
                &tree_root(&work),
                &invented_config(),
                Some(&InventedChecker),
            )
            .unwrap();
        let counts = engine.report().clone();
        let path = engine.close().unwrap();
        fs::copy(&path, work.join("index.before")).unwrap();
        format!(
            "offered {} accepted {} receipts {} committed {} failures {} wishes {} steps {}",
            adopted.offered,
            counts.accepted,
            counts.receipts,
            counts.committed,
            counts.failures,
            counts.wishes,
            counts.steps
        )
    } else {
        let path = work.join("home").join("index");
        let _gone = fs::remove_file(&path);
        let index = rebuild_index(&config.places, &config.settings).unwrap();
        index.write_file(&path).unwrap();
        format!("objects {}", index.len())
    };
    let millis = started.elapsed().as_millis();
    fs::write(report, format!("{} {millis} {line}\n", peak_rss_kib())).unwrap();
}

/// Where the tree lies: `SMRITI_LARGE_TREE` if set (it is only read, so it may lie on another
/// file system than the places), else `tree` in the work folder.
fn tree_root(work: &Path) -> PathBuf {
    std::env::var_os("SMRITI_LARGE_TREE").map_or_else(|| work.join("tree"), PathBuf::from)
}

fn run_child(work: &Path, mode: &str) -> String {
    let report = work.join(format!("report-{mode}.txt"));
    let exe = std::env::current_exe().unwrap();
    let args = [
        "--exact",
        "child_fill_or_rebuild",
        "--ignored",
        "--test-threads=1",
    ];
    let tool = std::env::var_os("SMRITI_TIME_TOOL").filter(|_| mode == "rebuild");
    let mut command = match &tool {
        Some(tool) => {
            let mut command = Command::new(tool);
            command.arg("-v").arg(&exe);
            command
        }
        None => Command::new(&exe),
    };
    let status = command
        .args(args)
        .env("SMRITI_CHILD_MODE", mode)
        .env("SMRITI_CHILD_WORK", work)
        .env("SMRITI_CHILD_REPORT", &report)
        .status()
        .unwrap();
    assert!(status.success(), "{mode} child failed");
    fs::read_to_string(report).unwrap()
}

// covers: REQ-ENGINE-007
#[test]
#[ignore = "large: 100,000 files; run on the build box with --ignored"]
fn rebuild_100k_files_from_the_files() {
    let files = std::env::var("SMRITI_LARGE_FILES").map_or(100_000, |text| text.parse().unwrap());
    let work = fresh_folder("large");
    let root = tree_root(&work);
    fs::create_dir_all(&root).unwrap();
    let started = Instant::now();
    let spec = TreeSpec {
        seed: 2026,
        files,
        sources: 4,
        group_files_max: 40,
        anomalies: false,
    };
    let tree = generate_tree(&root, &spec).unwrap();
    eprintln!(
        "generated {} files, {} bytes, {} groups in {} ms",
        tree.files,
        tree.bytes,
        tree.groups,
        started.elapsed().as_millis()
    );
    let fill = run_child(&work, "fill");
    eprintln!("fill: peak KiB, ms, counts: {fill}");
    let rebuild = run_child(&work, "rebuild");
    eprintln!("rebuild: peak KiB, ms, counts: {rebuild}");
    let before = fs::read(work.join("index.before")).unwrap();
    let after = fs::read(work.join("home").join("index")).unwrap();
    eprintln!("index file: {} bytes", before.len());
    assert!(
        before == after,
        "the rebuilt index differs from the index before"
    );
    assert!(rebuild.contains(&format!("objects {files}")), "{rebuild}");
    if std::env::var_os("SMRITI_LARGE_KEEP").is_none() {
        fs::remove_dir_all(&work).unwrap();
        let _tree_elsewhere = fs::remove_dir_all(&root);
    }
}
