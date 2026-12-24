#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::panic,
    clippy::cognitive_complexity,
    clippy::too_many_lines
)]
//! Adopting a large invented tree under a memory cap. The tree is generated here; the adoption
//! runs in a child process (this test binary again, one ignored test), so the peak resident
//! memory measured (`VmHWM` on Linux) is the adoption's alone, test harness included. The child
//! runs twice, and the two listings must be the same bytes.
//!
//! `cargo test -p smriti-layout --test adopt_large` runs 2,000 files;
//! `cargo test -p smriti-layout --test adopt_large -- --ignored --nocapture adopt_100k` runs
//! `SMRITI_LARGE_FILES` files (default 100,000).

mod support;

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use smriti_layout::adopted::listing::write_adopted_listing;
use smriti_layout::generator::{InventedChecker, TreeSpec, generate_tree, invented_config};
use smriti_store::sha256_of;

/// The whole program's memory aim on the small box, in KiB.
const MEMORY_CAP_KIB: u64 = 64 * 1024;

/// Peak resident memory of this process in KiB, where the system says it.
fn peak_rss_kib() -> Option<u64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

/// The child: adopts `SMRITI_CHILD_ROOT`, writes the listing to `SMRITI_CHILD_OUT` and its peak
/// memory and counts to `SMRITI_CHILD_REPORT`. Does nothing when run without them.
#[test]
#[ignore = "run by the parent tests in a child process"]
fn child_adopt_and_report() {
    let Some(root) = std::env::var_os("SMRITI_CHILD_ROOT") else {
        return;
    };
    let out_path = PathBuf::from(std::env::var_os("SMRITI_CHILD_OUT").unwrap());
    let report_path = PathBuf::from(std::env::var_os("SMRITI_CHILD_REPORT").unwrap());
    let started = Instant::now();
    let mut out = BufWriter::new(File::create(&out_path).unwrap());
    let summary = write_adopted_listing(
        Path::new(&root),
        &invented_config(),
        Some(&InventedChecker),
        &mut out,
    )
    .unwrap();
    out.flush().unwrap();
    let millis = started.elapsed().as_millis();
    let peak = peak_rss_kib().unwrap_or(0);
    let report = format!("{peak} {} {} {millis}\n", summary.objects, summary.bytes);
    fs::write(report_path, report).unwrap();
}

/// What one child run measured.
struct ChildRun {
    peak_kib: u64,
    objects: u64,
    bytes: u64,
    millis: u64,
    listing: PathBuf,
}

fn run_child(root: &Path, work: &Path, label: &str) -> ChildRun {
    let listing = work.join(format!("listing-{label}.txt"));
    let report = work.join(format!("report-{label}.txt"));
    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "child_adopt_and_report",
            "--ignored",
            "--test-threads=1",
        ])
        .env("SMRITI_CHILD_ROOT", root)
        .env("SMRITI_CHILD_OUT", &listing)
        .env("SMRITI_CHILD_REPORT", &report)
        .status()
        .unwrap();
    assert!(status.success());
    let text = fs::read_to_string(report).unwrap();
    let numbers: Vec<u64> = text
        .split_whitespace()
        .map(|word| word.parse().unwrap())
        .collect();
    ChildRun {
        peak_kib: numbers[0],
        objects: numbers[1],
        bytes: numbers[2],
        millis: numbers[3],
        listing,
    }
}

fn digest_of(path: &Path) -> [u8; 32] {
    sha256_of(&mut File::open(path).unwrap(), 65_536).unwrap().1
}

fn adopt_under_cap(files: u32) {
    let work = support::fresh_folder(&format!("large-{files}"));
    let root = work.join("tree");
    fs::create_dir(&root).unwrap();
    let started = Instant::now();
    let spec = TreeSpec {
        seed: 2026,
        files,
        sources: 4,
        group_files_max: 40,
        anomalies: true,
    };
    let tree = generate_tree(&root, &spec).unwrap();
    eprintln!(
        "generated {} files, {} bytes, {} groups in {} ms",
        tree.files,
        tree.bytes,
        tree.groups,
        started.elapsed().as_millis()
    );
    let empty = work.join("empty");
    fs::create_dir(&empty).unwrap();
    let baseline = run_child(&empty, &work, "baseline");
    let first = run_child(&root, &work, "first");
    let second = run_child(&root, &work, "second");
    for run in [&baseline, &first, &second] {
        eprintln!(
            "child: peak {} KiB, {} objects, {} bytes, {} ms",
            run.peak_kib, run.objects, run.bytes, run.millis
        );
    }
    assert_eq!(first.objects, u64::from(files));
    assert_eq!(first.bytes, tree.bytes);
    assert_eq!(
        digest_of(&first.listing),
        digest_of(&second.listing),
        "listings differ"
    );
    if cfg!(target_os = "linux") {
        assert!(first.peak_kib > 0, "no VmHWM");
        assert!(
            first.peak_kib < MEMORY_CAP_KIB,
            "peak {} KiB",
            first.peak_kib
        );
        assert!(
            second.peak_kib < MEMORY_CAP_KIB,
            "peak {} KiB",
            second.peak_kib
        );
    }
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-LAYOUT-013, REQ-LAYOUT-011
#[test]
fn adopt_2000_files_under_the_memory_cap() {
    adopt_under_cap(2_000);
}

// covers: REQ-LAYOUT-013, REQ-LAYOUT-011
#[test]
#[ignore = "large: 100,000 files; run on the build box with --ignored"]
fn adopt_100k_files_under_the_memory_cap() {
    let files = std::env::var("SMRITI_LARGE_FILES").map_or(100_000, |text| text.parse().unwrap());
    adopt_under_cap(files);
}
