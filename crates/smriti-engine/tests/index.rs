//! The paged index: the same canonical bytes, records and scan answers whatever its budgets
//! (so a rebuild is byte-identical however the pages fall); a torn page found and never
//! trusted; and its peak memory at 100,000 and 1,000,000 objects, measured in a child process.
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
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

use smriti_core::{
    ByteCount, CheckOutcome, DecodeError, DomainDeclaration, DomainLevel, DurationMs, Fact, Label,
    LabelChange, ObjectId, PartsPerBillion, PlaceDeclaration, ScanOrder, TimeMs,
};
use smriti_engine::{Index, IndexLimits, ScanRequest, ScanRule};
use smriti_store::sha256_bytes;
use support::{nodes, place};

const DAY_MS: u64 = 86_400_000;

fn object(n: u64) -> ObjectId {
    ObjectId(sha256_bytes(&n.to_le_bytes()))
}

/// The declarations of three places on three devices at two sites.
fn declarations() -> Vec<Fact> {
    let mut facts = Vec::new();
    for (n, site) in [(1_u8, 1_u32), (2, 1), (3, 2)] {
        let (site, device, volume) = nodes(site, u32::from(n));
        let node = |node, level, parent| {
            Fact::DomainDeclared(DomainDeclaration {
                node,
                level,
                parent,
                shock_ppb_year: PartsPerBillion(1_000_000),
            })
        };
        facts.push(node(site, DomainLevel::Site, None));
        facts.push(node(device, DomainLevel::Device, Some(site)));
        facts.push(node(volume, DomainLevel::Volume, Some(device)));
        facts.push(Fact::PlaceDeclared(PlaceDeclaration {
            place: place(n),
            volume,
            can_hold: true,
            offline_only: false,
            check_age_max: DurationMs(30 * DAY_MS),
            failure_ppb_year: PartsPerBillion(20_000_000),
            damage_ppb_year: PartsPerBillion(5_000_000),
        }));
    }
    facts
}

/// Object `n` accepted and stored at two places at moment `at`.
fn filed(n: u64, at: u64) -> [Fact; 3] {
    let object = object(n);
    [
        Fact::Accepted {
            object,
            size: ByteCount(1_000 + n),
            derived_from: None,
            foreign: Vec::new(),
        },
        Fact::Stored {
            object,
            place: place(1),
            at: TimeMs(at),
        },
        Fact::Stored {
            object,
            place: place(2 + (n % 2) as u8),
            at: TimeMs(at),
        },
    ]
}

/// The first `count` of three labels for object `n`, keys in order.
fn labels_of(n: u64, count: usize) -> Vec<Label> {
    let label = |key: &str, value: String| Label {
        key: key.to_owned(),
        value,
    };
    vec![
        label("collection", format!("collection-{}", n % 17)),
        label("series", format!("series-{}", n % 101)),
        label("year", format!("{}", 2_000 + n % 26)),
    ]
    .into_iter()
    .take(count)
    .collect()
}

fn labelled(n: u64, count: usize) -> Fact {
    Fact::Labelled(LabelChange {
        object: object(n),
        set: labels_of(n, count),
        unset: Vec::new(),
    })
}

/// Builds an index of `count` objects with `limits`; every seventh object is checked again
/// later (after it may have gone to disk), and every eleventh found damaged at place 1. With
/// `labels` above zero every object gets that many labels, the next object's before it is
/// accepted, and every thirteenth loses its first label again later.
fn build(count: u64, limits: IndexLimits, labels: usize) -> Index {
    let mut index = Index::new(None, limits);
    for fact in declarations() {
        index.apply(&fact).unwrap();
    }
    for n in 0..count {
        if labels > 0 && n + 1 < count {
            index.apply(&labelled(n + 1, labels)).unwrap();
        }
        for fact in filed(n, 1_000 + n) {
            index.apply(&fact).unwrap();
        }
        if labels > 0 && n % 13 == 0 && n > 20 {
            let unset = Fact::Labelled(LabelChange {
                object: object(n - 20),
                set: Vec::new(),
                unset: vec!["collection".to_owned()],
            });
            index.apply(&unset).unwrap();
        }
        if n % 97 == 0 && n > 0 {
            for back in (0..n).step_by(7).take(20) {
                let outcome = if back % 11 == 0 {
                    CheckOutcome::Damaged
                } else {
                    CheckOutcome::Intact
                };
                let checked = Fact::Checked {
                    object: object(back),
                    place: place(1),
                    outcome,
                    at: TimeMs(2_000_000 + n),
                };
                index.apply(&checked).unwrap();
            }
        }
    }
    index
}

fn tiny() -> IndexLimits {
    IndexLimits {
        memtable_bytes: 4_096,
        cache_bytes: 8_192,
        page_bytes: 1_024,
    }
}

fn roomy() -> IndexLimits {
    IndexLimits {
        memtable_bytes: usize::MAX,
        cache_bytes: usize::MAX,
        page_bytes: 65_536,
    }
}

fn scans(index: &Index) -> Vec<String> {
    let rule = ScanRule {
        level: DomainLevel::Device,
        target: 3,
        lead: DurationMs(DAY_MS),
    };
    let places = [place(1), place(2), place(3)];
    let mut answers = Vec::new();
    for (order, after, as_of) in [
        (ScanOrder::Repair, None, 10_000_000),
        (ScanOrder::Check, None, 40 * DAY_MS),
        (ScanOrder::Check, Some(object(5)), 40 * DAY_MS),
    ] {
        let request = ScanRequest {
            order,
            after,
            limit: 64,
            as_of: TimeMs(as_of),
            at_places: &places,
        };
        let answer = index.scan(rule, &request).unwrap();
        answers.push(format!("{answer:?}"));
    }
    answers
}

// covers: REQ-ENGINE-011
#[test]
fn a_paged_index_gives_the_same_bytes_records_and_scans_as_one_in_memory() {
    let paged = build(3_000, tiny(), 3);
    let whole = build(3_000, roomy(), 3);
    assert!(paged.folder().is_some(), "the tiny index went to disk");
    assert!(whole.folder().is_none(), "the roomy one stayed in memory");
    assert!(paged.cached_bytes() <= 8_192);
    assert_eq!(paged.len(), 3_000);
    assert_eq!(paged.bytes(), whole.bytes(), "the same canonical bytes");
    assert_eq!(paged.objects().count(), 3_000);
    let streamed: Vec<_> = paged.records().map(Result::unwrap).collect();
    let held: Vec<_> = whole.records().map(Result::unwrap).collect();
    assert_eq!(streamed, held, "records stream the same from pages");
    for n in (0..3_000).step_by(13) {
        assert_eq!(
            paged.record(object(n)).unwrap(),
            whole.record(object(n)).unwrap()
        );
    }
    assert_eq!(paged.record(object(10_000)).unwrap(), None);
    for n in (0..3_000).step_by(7) {
        assert_eq!(paged.labels(object(n)), whole.labels(object(n)));
    }
    assert_eq!(paged.labels(object(1)).len(), 3);
    assert_eq!(scans(&paged), scans(&whole));
    let folder = paged.folder().unwrap().to_path_buf();
    drop(paged);
    assert!(!folder.exists(), "the cache's folder goes with the index");
}

// covers: REQ-ENGINE-012
#[test]
fn a_torn_page_is_found_and_never_trusted() {
    let paged = build(2_000, tiny(), 0);
    let whole = build(2_000, roomy(), 0);
    let folder = paged.folder().unwrap().to_path_buf();
    let run = fs::read_dir(&folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut bytes = fs::read(&run).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x41;
    fs::write(&run, bytes).unwrap();
    let mut refused = 0;
    for n in 0..2_000 {
        match paged.record(object(n)) {
            Ok(found) => assert_eq!(
                found,
                whole.record(object(n)).unwrap(),
                "never a wrong record"
            ),
            Err(DecodeError::Truncated) => refused += 1,
            Err(other) => panic!("{other:?}"),
        }
    }
    assert!(refused > 0, "the torn page was found");
    assert!(
        paged.write_to(&mut std::io::sink()).is_err(),
        "no canonical bytes from a torn index"
    );
}

fn peak_rss_kib() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    status
        .lines()
        .find(|line| line.starts_with("VmHWM:"))
        .and_then(|line| line.split_whitespace().nth(1)?.parse().ok())
        .unwrap_or(0)
}

/// The child: builds an index of `SMRITI_INDEX_OBJECTS` objects with the default budgets, scans
/// it, looks records up, streams its canonical bytes, and reports.
#[test]
#[ignore = "run by the parent test in a child process"]
fn child_index_build_and_report() {
    let Ok(count) = std::env::var("SMRITI_INDEX_OBJECTS") else {
        return;
    };
    let count: u64 = count.parse().unwrap();
    let report = PathBuf::from(std::env::var_os("SMRITI_CHILD_REPORT").unwrap());
    let started = Instant::now();
    let labels: usize = std::env::var("SMRITI_INDEX_LABELS")
        .ok()
        .filter(|text| !text.is_empty())
        .map_or(0, |text| text.parse().unwrap());
    let index = build(count, IndexLimits::default(), labels);
    let built = started.elapsed().as_millis();
    let answers = scans(&index);
    for n in (0..count).step_by((count / 1_000).max(1) as usize) {
        assert!(index.record(object(n)).unwrap().is_some());
        if labels > 0 && n > 0 {
            assert!(!index.labels(object(n)).is_empty());
        }
    }
    let mut counter = Counter(0);
    index.write_to(&mut counter).unwrap();
    let millis = started.elapsed().as_millis();
    let line = format!(
        "{} {millis} built {built} ms, canonical {} bytes, cache {} bytes, scans {}",
        peak_rss_kib(),
        counter.0,
        index.cached_bytes(),
        answers.iter().map(String::len).sum::<usize>()
    );
    fs::write(report, line).unwrap();
}

struct Counter(u64);

impl std::io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len() as u64;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// covers: REQ-ENGINE-011
#[test]
#[ignore = "large: 100,000 and 1,000,000 objects; run on the build box with --ignored"]
fn the_index_of_100k_and_1m_objects_stays_under_64_mb() {
    let work = support::fresh_folder("index-large");
    for count in [100_000_u64, 1_000_000] {
        let report = work.join(format!("report-{count}.txt"));
        let exe = std::env::current_exe().unwrap();
        let args = [
            "--exact",
            "child_index_build_and_report",
            "--ignored",
            "--test-threads=1",
        ];
        let mut command = match std::env::var_os("SMRITI_TIME_TOOL") {
            Some(tool) => {
                let mut command = Command::new(tool);
                command.arg("-v").arg(&exe);
                command
            }
            None => Command::new(&exe),
        };
        let status = command
            .args(args)
            .env("SMRITI_INDEX_OBJECTS", count.to_string())
            .env(
                "SMRITI_INDEX_LABELS",
                std::env::var("SMRITI_INDEX_LABELS").unwrap_or_default(),
            )
            .env("SMRITI_CHILD_REPORT", &report)
            .status()
            .unwrap();
        assert!(status.success());
        let line = fs::read_to_string(&report).unwrap();
        eprintln!("{count} objects: peak KiB, ms, details: {line}");
        let peak: u64 = line.split_whitespace().next().unwrap().parse().unwrap();
        assert!(
            peak > 0 && peak < 64 * 1024,
            "{count} objects: peak {peak} KiB"
        );
    }
    fs::remove_dir_all(work).unwrap();
}
