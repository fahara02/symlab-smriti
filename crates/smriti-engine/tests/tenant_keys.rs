//! Per-object data keys under tenants' key-encryption keys: each object sealed with its own
//! key, intake refused until a tenant's key is escrowed, the tenant taken from the `tenant`
//! label, a retired key's data keys rewrapped without touching a copy, and crypto-shredding of
//! an object's key or a tenant's keys, named in the removal certificate.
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

use std::collections::BTreeSet;
use std::fs;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

use smriti_core::{
    CalendarMs, CopyState, DestroyedKey, GovernanceCommand, GovernanceKey, Label, LabelChange,
    LeftCopy, LeftReason, ObjectId, PersonId, PersonOverride, Reason, RemovalAsk, RemovalCause,
};
use smriti_engine::{
    CertificateKey, Engine, EngineConfig, EngineError, EscrowRequest, KeyError, KeyEvent, KeyRing,
    ManualHostClock, Offer, RecoverRequest, SystemHostClock, TenantName, escrow_tenant_key,
    kek_path, new_tenant_key, read_key_ledger, recover_tenant, rewrap_tenant, verify_certificate,
};
use smriti_layout::adopted::{self, Found};
use smriti_layout::generator::{InventedChecker, invented_config};
use smriti_layout::native;
use smriti_store::{
    EscrowCost, FolderPlace, FolderSetup, MAGIC_V2, Passphrase, Place, PlaceError, SealFault,
    SealedPlace,
};
use support::*;

/// A cheap derivation for the escrow bundles of these tests.
const CHEAP: EscrowCost = EscrowCost {
    memory_kib: 64,
    passes: 1,
    lanes: 1,
};
const START_MS: u64 = 1_800_000_000_000;
const TODAY: CalendarMs = CalendarMs(1_900_000_000_000);

fn tenant(name: &str) -> TenantName {
    TenantName::new(name).unwrap()
}

fn label(key: &str, value: &str) -> Label {
    Label {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// Escrows the current key of `name` in `work/<name>-<n>.escrow`; the bundle comes back.
fn escrow(work: &Path, name: &str, n: u32) -> PathBuf {
    let home = work.join("home");
    let bundle = work.join(format!("{name}-{n}.escrow"));
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    let request = EscrowRequest {
        passphrase: &passphrase,
        bundle: &bundle,
        cost: CHEAP,
    };
    escrow_tenant_key(&home, &tenant(name), &request, 2).unwrap();
    bundle
}

/// The archive's own key made and escrowed in `work/home`.
fn archive_key(work: &Path) -> [u8; 8] {
    let kek = new_tenant_key(&work.join("home"), &TenantName::archive(), 1).unwrap();
    let _bundle = escrow(work, "archive", 1);
    kek
}

/// Three places, those numbered in `sealed` sealed with the home's data keys.
fn sealed_config(work: &Path, sealed: &[usize]) -> EngineConfig {
    let mut config = three_places(work);
    for n in sealed {
        let spec = config.places[n - 1].clone();
        config.places[n - 1] = spec.with_tenant_keys(work.join("home"));
    }
    config
}

/// The data key id in the header of the sealed file at `path`.
fn header_id(path: &Path) -> [u8; 16] {
    let bytes = fs::read(path).unwrap();
    assert!(
        bytes.starts_with(MAGIC_V2),
        "{} sealed in format 2",
        path.display()
    );
    bytes[16..32].try_into().unwrap()
}

/// The offers of every data file of the invented tree at `root`.
fn offers(root: &Path) -> Vec<Offer> {
    let mut found = Vec::new();
    adopted::adopt(
        root,
        &invented_config(),
        Some(&InventedChecker),
        &mut |item| {
            if let Found::Object(entry) = item {
                found.push(Offer::from_adopted(root, &entry));
            }
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    found
}

fn key_error(result: Result<impl Sized, EngineError>) -> KeyError {
    match result {
        Err(EngineError::Keys(error)) => error,
        Err(other) => panic!("refused otherwise: {other}"),
        Ok(_) => panic!("not refused"),
    }
}

/// A file below `root/journal`, sealed.
fn a_journal_file(root: &Path) -> PathBuf {
    let mut folders = vec![root.join(smriti_engine::JOURNAL_FOLDER)];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                return path;
            }
        }
    }
    panic!("no journal file")
}

// covers: REQ-ENGINE-020
#[test]
fn objects_are_sealed_each_with_its_own_data_key_under_an_escrowed_tenant_key() {
    let work = fresh_folder("tenant-keys");
    let home = work.join("home");
    let config = sealed_config(&work, &[1]);
    let open = || Engine::open(&config, Box::new(SystemHostClock::new()));
    assert!(matches!(key_error(open()), KeyError::NoTenantKey(_)));
    let kek = new_tenant_key(&home, &TenantName::archive(), 1).unwrap();
    let refused = key_error(open());
    assert!(matches!(refused, KeyError::EscrowMissing(_)));
    assert_eq!(refused.code(), "escrow_missing");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = kek_path(&home, &TenantName::archive(), &kek);
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "only the owner reads a KEK file");
    }
    let _bundle = escrow(&work, "archive", 1);
    let (root, _) = tree(&work, "tree", plain(41, 10));
    let mut engine = open().unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let ring = KeyRing::open(&home).unwrap();
    let mut ids = BTreeSet::new();
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    assert!(objects.len() >= 4);
    for object in &objects {
        let record = engine.record(*object).unwrap().unwrap();
        assert!(matches!(
            record.copy_at(place(1)),
            Some(CopyState::Verified { .. })
        ));
        assert_eq!(
            copy_hash(engine.copies(place(1)).unwrap(), *object),
            Some(*object)
        );
        let content = content_path(&work.join("place-1"), *object);
        let id = header_id(&content);
        let entry = ring.entry_of(&object.0).unwrap().unwrap();
        assert_eq!(entry.id.0, id, "the copy names its object's data key");
        assert_eq!(entry.kek, kek);
        assert!(entry.tenant.is_archive());
        let manifest = content.with_file_name(native::MANIFEST_FILE);
        assert_eq!(
            header_id(&manifest),
            id,
            "the manifest is sealed with it too"
        );
        let plain = fs::read(content_path(&work.join("place-2"), *object)).unwrap();
        let sealed = fs::read(&content).unwrap();
        if plain.len() >= 16 {
            assert!(!sealed.windows(16).any(|seen| seen == &plain[..16]));
        }
        assert!(ids.insert(id), "one data key per object");
        let digests = ring.copy_digests(&object.0).unwrap();
        let stored = smriti_store::sha256_bytes(&sealed);
        assert!(
            digests.contains(&(place(1).0, stored)),
            "the copy's ciphertext digest is recorded"
        );
    }
    let journal = header_id(&a_journal_file(&work.join("place-1")));
    assert!(
        !ids.contains(&journal),
        "the bookkeeping has its own data key"
    );
    let events: Vec<KeyEvent> = read_key_ledger(&home)
        .unwrap()
        .iter()
        .map(|line| line.event)
        .collect();
    let created = KeyEvent::TenantKeyCreated {
        tenant: TenantName::archive(),
        kek,
    };
    assert_eq!(events[0], created);
    assert!(matches!(events[1], KeyEvent::Escrowed { key, .. } if key == kek));
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-021
#[test]
fn the_tenant_comes_from_the_tenant_label_and_its_escrow_gates_intake() {
    let work = fresh_folder("tenant-label");
    let home = work.join("home");
    let _kek = archive_key(&work);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(43, 6));
    let mut found = offers(&root).into_iter();
    let (first, second, third) = (
        found.next().unwrap(),
        found.next().unwrap(),
        found.next().unwrap(),
    );
    let (one, three) = (first.object(), third.object());
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    let office = vec![label("tenant", "office")];
    let refused = key_error(engine.offer_labelled(first.clone(), office.clone()));
    assert!(matches!(refused, KeyError::NoTenantKey(_)));
    let office_kek = new_tenant_key(&home, &tenant("office"), 3).unwrap();
    let refused = key_error(engine.offer_labelled(first.clone(), office.clone()));
    assert!(matches!(refused, KeyError::EscrowMissing(name) if name == tenant("office")));
    let _bundle = escrow(&work, "office", 1);
    engine.offer_labelled(first, office).unwrap();
    let bad = key_error(engine.offer_labelled(second, vec![label("tenant", "An Office")]));
    assert_eq!(bad.code(), "tenant_invalid");
    engine.offer(third).unwrap();
    engine.run_until_idle().unwrap();
    let ring = KeyRing::open(&home).unwrap();
    let entry = ring.entry_of(&one.0).unwrap().unwrap();
    assert_eq!((entry.tenant, entry.kek), (tenant("office"), office_kek));
    let id = header_id(&content_path(&work.join("place-3"), one));
    assert_eq!(
        entry.id.0, id,
        "both sealed places share the object's data key"
    );
    assert!(
        ring.entry_of(&three.0)
            .unwrap()
            .unwrap()
            .tenant
            .is_archive()
    );
    let change = LabelChange {
        object: one,
        set: vec![label("tenant", "elsewhere")],
        unset: Vec::new(),
    };
    let moved = key_error(engine.relabel(change));
    assert_eq!(moved.code(), "tenant_mismatch");
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-022, REQ-ENGINE-025
#[test]
fn retiring_a_tenant_key_rewraps_its_data_keys_and_touches_no_copy() {
    let work = fresh_folder("rewrap");
    let home = work.join("home");
    let old = archive_key(&work);
    let config = sealed_config(&work, &[1]);
    let (root, _) = tree(&work, "tree", plain(47, 8));
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    let _index = engine.close().unwrap();
    let before = fingerprint(&work.join("place-1"));
    let bytes = |object: ObjectId| fs::read(content_path(&work.join("place-1"), object)).unwrap();
    let sealed: Vec<Vec<u8>> = objects.iter().map(|object| bytes(*object)).collect();
    let new = new_tenant_key(&home, &TenantName::archive(), 5).unwrap();
    let refused = rewrap_tenant(&home, &TenantName::archive(), 6).unwrap_err();
    assert!(
        matches!(refused, KeyError::EscrowMissing(_)),
        "never onto an unescrowed key"
    );
    let _bundle = escrow(&work, "archive", 2);
    let done = rewrap_tenant(&home, &TenantName::archive(), 7).unwrap();
    assert_eq!(done.to, new);
    assert_eq!(done.retired, vec![old]);
    // Every object's key and the bookkeeping's.
    assert_eq!(done.from.get(&old), Some(&(objects.len() as u64 + 1)));
    let ring = KeyRing::open(&home).unwrap();
    for object in &objects {
        assert_eq!(ring.entry_of(&object.0).unwrap().unwrap().kek, new);
    }
    assert_eq!(
        fingerprint(&work.join("place-1")),
        before,
        "no copy rewritten"
    );
    let after: Vec<Vec<u8>> = objects.iter().map(|object| bytes(*object)).collect();
    assert_eq!(after, sealed);
    let events: Vec<KeyEvent> = read_key_ledger(&home)
        .unwrap()
        .iter()
        .map(|line| line.event)
        .collect();
    assert!(events.contains(&KeyEvent::Retired(old)));
    assert!(events.iter().any(|event| matches!(event,
        KeyEvent::Rewrapped { from, to, .. } if *from == old && *to == new)));
    let engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    for object in &objects {
        assert_eq!(
            copy_hash(engine.copies(place(1)).unwrap(), *object),
            Some(*object)
        );
    }
    let again = rewrap_tenant(&home, &TenantName::archive(), 8).unwrap();
    assert!(
        again.from.is_empty() && again.retired.is_empty(),
        "safe to run again"
    );
    let mut engine = engine;
    assert!(
        shelf(&work, 2)
            .iter()
            .any(|(_, kek)| *kek == smriti_store::to_hex(&old))
    );
    let shelved = engine.reshelve().unwrap();
    assert_eq!(shelved.failed, 0);
    let new_hex = smriti_store::to_hex(&new);
    for n in 1..=3 {
        let items = shelf(&work, n);
        assert_eq!(
            items.len(),
            objects.len() + 1,
            "every key shelved at place {n}"
        );
        assert!(
            items.iter().all(|(_, kek)| *kek == new_hex),
            "only the current KEK"
        );
    }
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

fn person(name: &str) -> PersonId {
    PersonId::new(name).unwrap()
}

/// Removal of `object` everywhere, going on without place 3, which is away.
fn remove_without_place_3(engine: &mut Engine, object: ObjectId) {
    let who = (person("keeper-a"), Reason::new("purge at once").unwrap());
    engine
        .set_governance_setting((GovernanceKey::PurgeWaitMs, 0), who, TODAY)
        .unwrap();
    let allow = GovernanceCommand::SetUnreachableOverride {
        allowed: true,
        by: person("keeper-c"),
        reason: Reason::new("a far disk is lost").unwrap(),
    };
    let retention = GovernanceCommand::SetRetention {
        object,
        until: TODAY,
        by: person("keeper-a"),
    };
    engine.govern(&[allow, retention], TODAY).unwrap();
    engine.set_away(place(3)).unwrap();
    let remove = GovernanceCommand::Remove(RemovalAsk {
        object,
        cause: RemovalCause::EndOfRetention,
        approvers: vec![person("keeper-a")],
        unreachable_override: Some(PersonOverride {
            by: person("keeper-c"),
            reason: Reason::new("the far disk is lost").unwrap(),
        }),
    });
    engine.govern(&[remove], TODAY).unwrap();
}

/// The data key ids on the shelf of the folder of place `n`, with the KEKs of their items.
fn shelf(work: &Path, n: u8) -> Vec<(String, String)> {
    let folder = work
        .join(format!("place-{n}"))
        .join(smriti_engine::SHELF_FOLDER);
    let Ok(ids) = fs::read_dir(&folder) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for id in ids {
        let id = id.unwrap().path();
        for kek in fs::read_dir(&id).unwrap() {
            let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
            found.push((name(&id), name(&kek.unwrap().path())));
        }
    }
    found
}

/// True when the shelf of place `n` holds an item of data key `id`.
fn shelf_holds(work: &Path, n: u8, id: &[u8; 16]) -> bool {
    let hex = smriti_store::to_hex(id);
    shelf(work, n).iter().any(|(held, _kek)| *held == hex)
}

/// The copy of `object` at the folder of place `n`, read through the home's key ring.
fn read_left(work: &Path, n: u8, object: ObjectId) -> Result<(), PlaceError> {
    let folder = FolderPlace::open(&work.join(format!("place-{n}")), FolderSetup::new(99)).unwrap();
    let ring = KeyRing::open(&work.join("home")).unwrap();
    let sealed = SealedPlace::new(folder, ring);
    let key = native::content_key(&smriti_layout::ObjectId(object.0)).unwrap();
    sealed.get(&key).map(|_reader| ())
}

// covers: REQ-ENGINE-023, REQ-ENGINE-024
#[test]
fn shredding_an_objects_key_reaches_a_copy_out_of_reach_and_the_certificate_names_it() {
    let work = fresh_folder("shred-object");
    let _kek = archive_key(&work);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(53, 6));
    let mut engine = Engine::open(&config, Box::new(ManualHostClock::new(START_MS))).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let first: ObjectId = engine.index().objects().next().unwrap();
    let held = key_error(engine.shred_object_key(first));
    assert_eq!(held.code(), "object_still_held");
    remove_without_place_3(&mut engine, first);
    assert!(
        read_left(&work, 3, first).is_ok(),
        "the copy left out of reach still opens"
    );
    let id = engine.shred_object_key(first).unwrap();
    assert!(matches!(
        read_left(&work, 3, first),
        Err(PlaceError::Sealing(SealFault::KeyDestroyed))
    ));
    let events: Vec<KeyEvent> = read_key_ledger(&work.join("home"))
        .unwrap()
        .iter()
        .map(|line| line.event)
        .collect();
    let destroyed = KeyEvent::DataKeyDestroyed {
        key: id.0,
        object: first.0,
    };
    assert!(events.contains(&destroyed));
    let key = CertificateKey::from_seed([5; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    assert_eq!(issued.len(), 1);
    let body = &issued[0].body;
    let left = LeftCopy {
        place: place(3),
        reason: LeftReason::Unreachable,
    };
    assert_eq!(body.left, vec![left], "left, its keys destroyed");
    // The shelves of places 1 and 2 lost their copy; place 3, away, keeps one.
    assert!(!shelf_holds(&work, 1, &id.0) && !shelf_holds(&work, 2, &id.0));
    assert!(shelf_holds(&work, 3, &id.0));
    let copy_left = DestroyedKey::KeyCopyLeft {
        id: id.0,
        place: place(3),
    };
    assert!(matches!(body.keys_destroyed.as_slice(),
        [DestroyedKey::DataKey { id: named, .. }, left] if *named == id.0 && *left == copy_left));
    verify_certificate(&issued[0], Some(&key.public_key())).unwrap();
    let again = key_error(engine.shred_object_key(first));
    assert_eq!(again.code(), "no_data_key");
    // Back in reach: the reshelving takes the copy off its shelf.
    engine.attach(place(3)).unwrap();
    let shelved = engine.reshelve().unwrap();
    assert_eq!(shelved.failed, 0);
    assert!(!shelf_holds(&work, 3, &id.0));
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-023, REQ-ENGINE-024
#[test]
fn shredding_a_tenants_keys_destroys_them_and_their_escrow_and_the_certificate_names_it() {
    let work = fresh_folder("shred-tenant");
    let home = work.join("home");
    let _kek = archive_key(&work);
    let office_kek = new_tenant_key(&home, &tenant("office"), 3).unwrap();
    let bundle = escrow(&work, "office", 1);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(59, 4));
    let mut engine = Engine::open(&config, Box::new(ManualHostClock::new(START_MS))).unwrap();
    let offer = offers(&root).remove(0);
    let object = offer.object();
    engine
        .offer_labelled(offer, vec![label("tenant", "office")])
        .unwrap();
    engine.run_until_idle().unwrap();
    let kept = key_error(engine.shred_tenant_keys(&TenantName::archive(), &[]));
    assert_eq!(kept.code(), "archive_key_kept");
    let held =
        key_error(engine.shred_tenant_keys(&tenant("office"), std::slice::from_ref(&bundle)));
    assert_eq!(held.code(), "object_still_held");
    assert!(bundle.exists(), "nothing destroyed while held");
    remove_without_place_3(&mut engine, object);
    let keks = engine
        .shred_tenant_keys(&tenant("office"), std::slice::from_ref(&bundle))
        .unwrap();
    assert_eq!(keks, vec![office_kek]);
    assert!(!bundle.exists());
    assert!(!kek_path(&home, &tenant("office"), &office_kek).exists());
    assert!(matches!(
        read_left(&work, 3, object),
        Err(PlaceError::Sealing(SealFault::KeyDestroyed))
    ));
    let key = CertificateKey::from_seed([6; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    assert!(matches!(issued[0].body.keys_destroyed.as_slice(),
        [DestroyedKey::TenantKey { id, .. }] if *id == office_kek));
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-025
#[test]
fn the_data_keys_are_recovered_from_one_place_and_the_kek_escrow_alone() {
    let work = fresh_folder("recover");
    let home = work.join("home");
    let _kek = home_archive_key(&work);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(61, 8));
    let mut engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let objects: Vec<ObjectId> = engine.index().objects().collect();
    let _index = engine.close().unwrap();
    let plain: Vec<Vec<u8>> = objects
        .iter()
        .map(|object| fs::read(content_path(&work.join("place-2"), *object)).unwrap())
        .collect();
    for n in 1..=3 {
        assert_eq!(
            shelf(&work, n).len(),
            objects.len() + 1,
            "shelved at place {n}"
        );
    }
    let raw = fs::read_to_string(a_shelf_item(&work, 2)).unwrap();
    assert!(
        !raw.contains("archive") && !raw.contains("tenant"),
        "the shelf tells nothing"
    );
    // The home is lost: keys, ledger, index, everything.
    fs::remove_dir_all(&home).unwrap();
    assert!(Engine::open(&config, Box::new(SystemHostClock::new())).is_err());
    let passphrase = Passphrase::new("an invented passphrase".to_owned()).unwrap();
    let bundle = work.join("archive-key.escrow");
    let request = RecoverRequest {
        tenant: TenantName::archive(),
        bundle: &bundle,
        passphrase: &passphrase,
        at_ms: 9,
    };
    // Place 3 alone survives.
    let recovered = recover_tenant(&home, &request, &config.places[2..]).unwrap();
    assert_eq!(recovered.places_read, 1);
    assert_eq!(recovered.restored, objects.len() as u64 + 1);
    let again = recover_tenant(&home, &request, &config.places[2..]).unwrap();
    assert_eq!(again.restored, 0, "safe to run again");
    let engine = Engine::open(&config, Box::new(SystemHostClock::new())).unwrap();
    assert_eq!(engine.index().objects().count(), objects.len());
    for (object, plain) in objects.iter().zip(&plain) {
        for n in [1, 3] {
            let key = native::content_key(&smriti_layout::ObjectId(object.0)).unwrap();
            let mut back = Vec::new();
            let mut reader = engine.copies(place(n)).unwrap().get(&key).unwrap();
            std::io::Read::read_to_end(&mut reader, &mut back).unwrap();
            assert_eq!(&back, plain, "byte for byte at place {n}");
        }
    }
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

/// One shelf item's file at the folder of place `n`.
fn a_shelf_item(work: &Path, n: u8) -> PathBuf {
    let folder = work
        .join(format!("place-{n}"))
        .join(smriti_engine::SHELF_FOLDER);
    let id = fs::read_dir(folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::read_dir(id).unwrap().next().unwrap().unwrap().path()
}

fn ledger_events(work: &Path) -> Vec<KeyEvent> {
    read_key_ledger(&work.join("home"))
        .unwrap()
        .iter()
        .map(|line| line.event)
        .collect()
}

// covers: REQ-ENGINE-026
#[test]
fn a_returning_place_loses_the_destroyed_key_before_it_serves_a_read() {
    let work = fresh_folder("returning");
    let _kek = archive_key(&work);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(67, 6));
    let mut engine = Engine::open(&config, Box::new(ManualHostClock::new(START_MS))).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let first: ObjectId = engine.index().objects().next().unwrap();
    remove_without_place_3(&mut engine, first);
    let id = engine.shred_object_key(first).unwrap();
    assert!(
        shelf_holds(&work, 3, &id.0),
        "place 3 was away: its copy is left"
    );
    // Back: the copy is gone the moment the place is attached, before any read from it.
    engine.attach(place(3)).unwrap();
    assert!(
        !shelf_holds(&work, 3, &id.0),
        "taken off before the place serves a read"
    );
    let removed = KeyEvent::KeyCopyRemoved {
        key: id.0,
        place: place(3),
    };
    assert!(
        ledger_events(&work).contains(&removed),
        "recorded in the key ledger"
    );
    let key = CertificateKey::from_seed([7; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    let keys = &issued[0].body.keys_destroyed;
    let left = DestroyedKey::KeyCopyLeft {
        id: id.0,
        place: place(3),
    };
    assert!(keys.contains(&left), "{keys:?}");
    assert!(
        keys.iter().any(|named| matches!(named,
            DestroyedKey::KeyCopyRemoved { id: gone, place: at, .. }
                if *gone == id.0 && *at == place(3))),
        "the certificate says the copy was taken off when the place came back: {keys:?}"
    );
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}

// covers: REQ-ENGINE-027
#[test]
fn a_place_no_longer_configured_is_named_as_maybe_keeping_a_copy() {
    let work = fresh_folder("unconfigured");
    let _kek = archive_key(&work);
    let config = sealed_config(&work, &[1, 3]);
    let (root, _) = tree(&work, "tree", plain(71, 6));
    let mut engine = Engine::open(&config, Box::new(ManualHostClock::new(START_MS))).unwrap();
    engine
        .adopt_tree(&root, &invented_config(), Some(&InventedChecker))
        .unwrap();
    let first: ObjectId = engine.index().objects().next().unwrap();
    let _index = engine.close().unwrap();
    let shelf_place = KeyEvent::ShelfPlace { place: place(3) };
    assert!(
        ledger_events(&work).contains(&shelf_place),
        "every shelf place is recorded"
    );
    // Place 3, a disk now kept in a cupboard, is taken out of the configuration.
    let mut fewer = config.clone();
    fewer.places.truncate(2);
    let mut engine = Engine::open(&fewer, Box::new(ManualHostClock::new(START_MS))).unwrap();
    remove_without_place_3(&mut engine, first);
    let id = engine.shred_object_key(first).unwrap();
    let key = CertificateKey::from_seed([8; 32]);
    let issued = engine.issue_certificates(&key, TODAY).unwrap();
    let keys = &issued[0].body.keys_destroyed;
    let maybe_key = DestroyedKey::KeyCopyMayBeLeft {
        id: id.0,
        place: place(3),
    };
    let maybe_copy = DestroyedKey::CopyMayBeLeft { place: place(3) };
    assert!(keys.contains(&maybe_key), "{keys:?}");
    assert!(keys.contains(&maybe_copy), "{keys:?}");
    assert!(
        !keys.contains(&DestroyedKey::ConfiguredPlacesOnly),
        "places were tracked"
    );
    assert!(
        !keys
            .iter()
            .any(|named| matches!(named, DestroyedKey::KeyCopyLeft { .. })),
        "no configured place was out of reach"
    );
    verify_certificate(&issued[0], Some(&key.public_key())).unwrap();
    let _index = engine.close().unwrap();
    fs::remove_dir_all(&work).unwrap();
}
