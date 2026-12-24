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
//! The adopted layout on a small invented tree with one of each anomaly.

mod support;

use std::ops::ControlFlow;
use std::path::Path;

use smriti_layout::adopted::listing::write_adopted_listing;
use smriti_layout::adopted::{
    AdoptConfig, AdoptedEntry, DigestCheck, ForeignCheck, ForeignDigestChecker, Found,
    ManifestRead, SkipReason, adopt,
};
use smriti_layout::generator::{
    INVENTED_METHOD, InventedChecker, TreeSpec, generate_tree, invented_config,
};
use smriti_layout::{LayoutError, ObjectId};
use smriti_store::sha256_bytes;

const SPEC: TreeSpec = TreeSpec {
    seed: 7,
    files: 40,
    sources: 2,
    group_files_max: 5,
    anomalies: true,
};

fn collect(
    root: &Path,
    config: &AdoptConfig,
    checker: Option<&dyn ForeignDigestChecker>,
) -> Vec<Found> {
    let mut found = Vec::new();
    let _summary = adopt(root, config, checker, &mut |item| {
        found.push(item);
        ControlFlow::Continue(())
    })
    .unwrap();
    found
}

fn objects(found: &[Found]) -> Vec<&AdoptedEntry> {
    found
        .iter()
        .filter_map(|item| {
            if let Found::Object(entry) = item {
                Some(entry)
            } else {
                None
            }
        })
        .collect()
}

fn invented_tree(label: &str) -> std::path::PathBuf {
    let root = support::fresh_folder(label);
    let summary = generate_tree(&root, &SPEC).unwrap();
    assert_eq!(summary.files, 40);
    root
}

// covers: REQ-LAYOUT-006, REQ-LAYOUT-007
#[test]
fn every_data_file_is_adopted_with_its_whole_file_hash() {
    let root = invented_tree("adopt");
    let found = collect(&root, &invented_config(), Some(&InventedChecker));
    let adopted = objects(&found);
    assert_eq!(adopted.len(), 40);
    for entry in &adopted {
        let path = root
            .join(&entry.source)
            .join(&entry.group)
            .join(&entry.file);
        let bytes = std::fs::read(path).unwrap();
        assert_eq!(entry.id, ObjectId(sha256_bytes(&bytes)));
        assert_eq!(entry.size, u64::try_from(bytes.len()).unwrap());
    }
    let missing = adopted
        .iter()
        .filter(|entry| entry.manifest == ManifestRead::Missing)
        .count();
    let not_json = adopted
        .iter()
        .filter(|entry| entry.manifest == ManifestRead::NotJson)
        .count();
    let differs = adopted
        .iter()
        .filter(|entry| entry.stated_whole == DigestCheck::Differs)
        .count();
    let sender = adopted
        .iter()
        .filter(|entry| entry.foreign_check == ForeignCheck::Differs)
        .count();
    let checked = adopted
        .iter()
        .filter(|entry| entry.foreign_check == ForeignCheck::Matches)
        .count();
    assert_eq!(
        (missing, not_json, differs, sender, checked),
        (1, 1, 1, 1, 37)
    );
}

// covers: REQ-LAYOUT-008
#[test]
fn the_sender_hash_is_kept_by_name_and_checked_only_with_a_checker() {
    let root = invented_tree("foreign");
    let unchecked = collect(&root, &invented_config(), None);
    let adopted = objects(&unchecked);
    assert!(
        adopted
            .iter()
            .all(|entry| entry.foreign_check == ForeignCheck::NotChecked)
    );
    let kept = adopted
        .iter()
        .filter_map(|entry| entry.foreign.as_ref())
        .count();
    assert_eq!(kept, 38);
    assert!(
        adopted
            .iter()
            .filter_map(|entry| entry.foreign.as_ref())
            .all(|digest| digest.method == INVENTED_METHOD)
    );
    let mut renamed = invented_config();
    renamed.foreign_digest_method = "another-method".to_owned();
    let other = collect(&root, &renamed, Some(&InventedChecker));
    assert!(
        objects(&other)
            .iter()
            .all(|entry| entry.foreign_check == ForeignCheck::NotChecked)
    );
}

// covers: REQ-LAYOUT-009
#[test]
fn non_data_folders_and_strays_are_reported_not_adopted() {
    let root = invented_tree("skip");
    let found = collect(&root, &invented_config(), None);
    let mut skipped: Vec<(String, SkipReason)> = found
        .iter()
        .filter_map(|item| match item {
            Found::Skipped { path, reason } => Some((path.clone(), *reason)),
            Found::Object(_) | Found::OrphanManifest { .. } => None,
        })
        .collect();
    skipped.sort();
    let wanted = vec![
        ("_bin".to_owned(), SkipReason::NotData),
        ("_incoming".to_owned(), SkipReason::NotData),
        ("_journal".to_owned(), SkipReason::NotData),
        ("_status".to_owned(), SkipReason::NotData),
        (
            "source-00/group-000000/nested".to_owned(),
            SkipReason::FolderInGroup,
        ),
        ("source-00/readme.txt".to_owned(), SkipReason::NotInAGroup),
        ("stray-at-root.txt".to_owned(), SkipReason::NotInAGroup),
    ];
    assert_eq!(skipped, wanted);
    let orphans: Vec<&Found> = found
        .iter()
        .filter(|item| matches!(item, Found::OrphanManifest { .. }))
        .collect();
    let ghost = Found::OrphanManifest {
        path: "source-00/group-000000/ghost.dat.manifest.json".to_owned(),
    };
    assert_eq!(orphans, vec![&ghost]);
}

// covers: REQ-LAYOUT-010
#[test]
fn adoption_never_writes_into_the_tree() {
    let root = invented_tree("readonly");
    let before = support::fingerprint(&root);
    let mut sink = Vec::new();
    let _summary =
        write_adopted_listing(&root, &invented_config(), Some(&InventedChecker), &mut sink)
            .unwrap();
    assert_eq!(support::fingerprint(&root), before);
}

// covers: REQ-LAYOUT-011
#[test]
fn the_listing_is_the_same_on_every_run_and_every_copy() {
    let first_root = invented_tree("listing-a");
    let second_root = invented_tree("listing-b");
    let config = invented_config();
    let mut runs: Vec<Vec<u8>> = Vec::new();
    for root in [&first_root, &first_root, &second_root] {
        let mut out = Vec::new();
        let summary =
            write_adopted_listing(root, &config, Some(&InventedChecker), &mut out).unwrap();
        assert_eq!(
            (summary.objects, summary.orphans, summary.skipped),
            (40, 1, 7)
        );
        runs.push(out);
    }
    assert_eq!(runs[0], runs[1]);
    assert_eq!(runs[0], runs[2]);
    let text = String::from_utf8(runs.swap_remove(0)).unwrap();
    assert!(text.starts_with("smriti-adopted-listing 1\n"));
    assert!(text.contains(" manifest=missing whole=not-stated foreign=- check=not-checked\n"));
    assert!(text.contains("skip _incoming not-data\n"));
}

// covers: REQ-LAYOUT-012
#[test]
fn a_group_larger_than_the_bound_is_refused() {
    let root = invented_tree("bound");
    let mut config = invented_config();
    config.entries_per_folder_max = 3;
    let result = adopt(
        &root,
        &config,
        None,
        &mut |_found| ControlFlow::Continue(()),
    );
    assert!(matches!(
        result,
        Err(LayoutError::FolderTooLarge { entries_max: 3 })
    ));
}

// covers: REQ-LAYOUT-009
#[cfg(unix)]
#[test]
fn links_are_never_followed() {
    let root = invented_tree("link");
    let group = root.join("source-01").join("group-000001");
    std::os::unix::fs::symlink("/etc/hostname", group.join("linked.dat")).unwrap();
    let found = collect(&root, &invented_config(), None);
    let link = Found::Skipped {
        path: "source-01/group-000001/linked.dat".to_owned(),
        reason: SkipReason::Link,
    };
    assert!(found.contains(&link));
}

// covers: REQ-LAYOUT-006
#[test]
fn a_walk_can_be_stopped() {
    let root = invented_tree("stop");
    let mut seen: u32 = 0;
    let summary = adopt(&root, &invented_config(), None, &mut |_found| {
        seen += 1;
        if seen == 5 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap();
    assert!(summary.stopped);
    assert_eq!(seen, 5);
}
