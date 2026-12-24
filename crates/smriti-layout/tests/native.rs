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
//! The native layout: extension 0004 paths, declarations, create-only objects with a sidecar
//! written last, and a listing rebuilt from the files alone.

mod support;

use std::io::Read;
use std::sync::Arc;

use smriti_layout::native::listing::write_native_listing;
use smriti_layout::native::manifest::ObjectManifest;
use smriti_layout::native::{self, ObjectState, spec};
use smriti_layout::{ForeignDigest, LayoutError, ObjectId};
use smriti_store::{FaultAt, FolderPlace, FolderSetup, Key, Place, PlaceId, PutStep, sha256_bytes};

fn manifest_of(content: &[u8], origin: &str) -> ObjectManifest {
    ObjectManifest {
        id: ObjectId(sha256_bytes(content)),
        size: u64::try_from(content.len()).unwrap(),
        origin: origin.to_owned(),
        derived_from: None,
        foreign: vec![ForeignDigest {
            method: "m".to_owned(),
            value: "v".to_owned(),
        }],
        names: vec!["item one.dat".to_owned()],
    }
}

fn read_text(place: &dyn Place, key: &str) -> String {
    let mut text = String::new();
    let _count = place
        .get(&Key::new(key).unwrap())
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

// covers: REQ-LAYOUT-001
#[test]
fn object_folders_follow_extension_0004() {
    // The example of the extension's own text: identifier "object-01".
    assert_eq!(
        native::object_folder_for("object-01"),
        "3c0/ff4/240/3c0ff4240c1e116dba14c7627f2319b58aa3d77606d0d90dfc6161608ac987d4"
    );
    let id = ObjectId(sha256_bytes(b"x"));
    assert_eq!(
        native::object_folder(&id),
        native::object_folder_for(&id.to_hex())
    );
}

// covers: REQ-LAYOUT-002
#[test]
fn a_store_declares_itself_and_carries_its_spec() {
    let place = support::fresh_place("declare");
    native::init(&place).unwrap();
    native::init(&place).unwrap();
    assert_eq!(read_text(&place, "0=smriti_store_1"), "smriti_store_1\n");
    assert!(read_text(&place, spec::LAYOUT_FILE).contains(spec::LAYOUT_EXTENSION));
    let config = format!("extensions/{}/config.json", spec::LAYOUT_EXTENSION);
    assert!(read_text(&place, &config).contains("\"tupleSize\": 3"));
    assert!(read_text(&place, spec::SPEC_FILE).contains("printf %s IDENTIFIER | sha256sum"));
}

// covers: REQ-LAYOUT-003
#[test]
fn an_object_is_written_once_and_read_back_with_its_manifest() {
    let place = support::fresh_place("object");
    native::init(&place).unwrap();
    let content = b"invented object bytes";
    let manifest = manifest_of(content, "source-00");
    let receipt = native::put_object(&place, &manifest, &mut &content[..]).unwrap();
    assert!(!receipt.already_there);
    let again = native::put_object(&place, &manifest, &mut &content[..]).unwrap();
    assert!(again.already_there);
    let state = native::read_object(&place, &manifest.id).unwrap();
    assert_eq!(state, ObjectState::Committed(manifest.clone()));
    let folder = native::object_folder(&manifest.id);
    assert_eq!(
        read_text(&place, &format!("{folder}/0=smriti_object_1")),
        "smriti_object_1\n"
    );
    let sidecar = read_text(&place, &format!("{folder}/manifest.txt.sha256"));
    assert_eq!(sidecar, native::sidecar_text(manifest.encode().as_bytes()));
}

// covers: REQ-LAYOUT-003
#[test]
fn a_manifest_is_never_replaced() {
    let place = support::fresh_place("replace");
    let content = b"bytes";
    let manifest = manifest_of(content, "source-00");
    let _receipt = native::put_object(&place, &manifest, &mut &content[..]).unwrap();
    let other = manifest_of(content, "source-01");
    let result = native::put_object(&place, &other, &mut &content[..]);
    assert!(
        matches!(result, Err(LayoutError::Mismatch(_))),
        "{result:?}"
    );
    let state = native::read_object(&place, &manifest.id).unwrap();
    assert_eq!(state, ObjectState::Committed(manifest));
}

// covers: REQ-LAYOUT-004
#[test]
fn bytes_that_do_not_hash_to_the_id_leave_an_unfinished_folder() {
    let place = support::fresh_place("identity");
    let manifest = manifest_of(b"what was promised", "source-00");
    let result = native::put_object(&place, &manifest, &mut &b"what arrived"[..]);
    assert!(
        matches!(result, Err(LayoutError::IdentityMismatch { .. })),
        "{result:?}"
    );
    assert_eq!(
        native::read_object(&place, &manifest.id).unwrap(),
        ObjectState::Unfinished
    );
}

// covers: REQ-LAYOUT-004
#[test]
fn a_crash_before_the_sidecar_leaves_an_unfinished_object_that_a_rewrite_completes() {
    let root = support::fresh_folder("crash");
    let mut setup = FolderSetup::new(1);
    let place = FolderPlace::create(&root, PlaceId([1; 16]), setup.clone()).unwrap();
    let content = b"crash bytes";
    let manifest = manifest_of(content, "source-00");
    // Write the object whole, then take its sidecar away, as if the crash came just before it.
    let _content = native::put_object(&place, &manifest, &mut &content[..]);
    drop(place);
    std::fs::remove_file(
        root.join(native::object_folder(&manifest.id))
            .join("manifest.txt.sha256"),
    )
    .unwrap();
    setup.instance = 2;
    setup.faults = Arc::new(FaultAt {
        crash_after: Some(PutStep::TempCreated),
        fsync_fails: None,
    });
    let broken = FolderPlace::open(&root, setup.clone()).unwrap();
    assert!(native::put_object(&broken, &manifest, &mut &content[..]).is_err());
    assert_eq!(
        native::read_object(&broken, &manifest.id).unwrap(),
        ObjectState::Unfinished
    );
    drop(broken);
    let place = FolderPlace::open(&root, FolderSetup::new(3)).unwrap();
    let receipt = native::put_object(&place, &manifest, &mut &content[..]).unwrap();
    assert!(!receipt.already_there);
    assert_eq!(
        native::read_object(&place, &manifest.id).unwrap(),
        ObjectState::Committed(manifest)
    );
}

// covers: REQ-LAYOUT-005
#[test]
fn the_native_listing_is_rebuilt_from_files_the_same_every_time() {
    let place = support::fresh_place("listing");
    native::init(&place).unwrap();
    for index in 0_u32..20 {
        let content = format!("object number {index}");
        let manifest = manifest_of(content.as_bytes(), "source-00");
        let _receipt = native::put_object(&place, &manifest, &mut content.as_bytes()).unwrap();
    }
    let broken = manifest_of(b"promised", "source-00");
    assert!(native::put_object(&place, &broken, &mut &b"other"[..]).is_err());
    let mut first = Vec::new();
    let summary = write_native_listing(&place, &mut first).unwrap();
    let mut second = Vec::new();
    let _summary = write_native_listing(&place, &mut second).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        (summary.objects, summary.unfinished, summary.unreadable),
        (20, 1, 0)
    );
    let text = String::from_utf8(first).unwrap();
    assert!(text.starts_with("smriti-native-listing 1\n"));
    assert!(
        text.ends_with("end objects=20 unfinished=1 unreadable=0 bytes=310\n"),
        "{text}"
    );
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("object "))
            .count(),
        20
    );
}
