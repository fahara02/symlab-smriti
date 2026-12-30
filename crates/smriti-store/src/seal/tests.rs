#[cfg(test)]
use std::fs;
// The sealed formats at chunk edges, damage and moves refused by type, and an old copy of
// format 1 read while new copies are sealed in format 2.
use std::io::{self, Cursor};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use super::stream::{HEADER_BYTES, TAG_BYTES, fault_of, read_header};
use super::*;
use crate::folder::{FolderPlace, FolderSetup};

static NEXT: AtomicU32 = AtomicU32::new(0);

fn fresh_folder(label: &str) -> PathBuf {
    let number = NEXT.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "smriti-seal-unit-{label}-{}-{number}",
        std::process::id()
    ));
    let _gone = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn file_key(keys: &MemoryKeys, at: &Key) -> FileKey {
    keys.for_new(at).unwrap()
}

/// `plain` sealed in format 2 for the place key `at`.
fn seal_two(plain: &[u8], file: &FileKey, at: &Key) -> Vec<u8> {
    let mut source = plain;
    let (header, format) = FormatTwo::sealing(file, at).unwrap();
    let mut reader = SealingReader::new(&mut source, header, Box::new(format));
    let mut sealed = Vec::new();
    let _count = reader.read_to_end(&mut sealed).unwrap();
    assert_eq!(reader.plain().unwrap().0, plain.len() as u64);
    sealed
}

/// `sealed` opened in format 2 as the file at `at`.
fn open_two(sealed: Vec<u8>, file: &FileKey, at: &Key) -> io::Result<Vec<u8>> {
    let mut source: Box<dyn Read + Send> = Box::new(Cursor::new(sealed));
    let header = read_header(&mut source)?;
    let format = FormatTwo::opening(&header, file, at).map_err(stream::fault_error)?;
    let mut reader = OpeningReader::new(source, Box::new(format));
    let mut plain = Vec::new();
    let _count = reader.read_to_end(&mut plain)?;
    Ok(plain)
}

// covers: REQ-SEAL-002, REQ-SEAL-007
#[test]
fn round_trips_at_chunk_edges() {
    let keys = MemoryKeys::new().unwrap();
    let at = Key::new("a/b").unwrap();
    let file = file_key(&keys, &at);
    let chunk = CHUNK_BYTES as usize;
    for size in [0, 1, chunk - 1, chunk, chunk + 1, 2 * chunk, 2 * chunk + 5] {
        let plain: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
        let sealed = seal_two(&plain, &file, &at);
        assert!(sealed.starts_with(MAGIC_V2));
        let size_back = plain_size(sealed.len() as u64);
        assert_eq!(size_back, Some(size as u64), "size {size}");
        assert_eq!(open_two(sealed, &file, &at).unwrap(), plain, "size {size}");
    }
    let one = seal_two(b"same bytes", &file, &at);
    let two = seal_two(b"same bytes", &file, &at);
    assert_ne!(one, two, "each file has its own salt and nonce prefix");
}

// covers: REQ-SEAL-004, REQ-SEAL-007
#[test]
fn changes_cuts_moves_and_wrong_keys_are_refused() {
    let keys = MemoryKeys::new().unwrap();
    let at = Key::new("a/b").unwrap();
    let file = file_key(&keys, &at);
    let plain = vec![3_u8; 2 * CHUNK_BYTES as usize + 9];
    let sealed = seal_two(&plain, &file, &at);
    let tampered = |bytes: Vec<u8>, at: &Key| fault_of(&open_two(bytes, &file, at).unwrap_err());
    let mut flipped = sealed.clone();
    flipped[100] ^= 1;
    assert_eq!(tampered(flipped, &at), Some(SealFault::Tampered));
    let whole_chunk = (CHUNK_BYTES + TAG_BYTES) as usize;
    let cut = sealed[..HEADER_BYTES as usize + whole_chunk].to_vec();
    assert_eq!(tampered(cut, &at), Some(SealFault::Tampered), "a cut");
    let moved = Key::new("a/c").unwrap();
    assert_eq!(
        tampered(sealed.clone(), &moved),
        Some(SealFault::Tampered),
        "a move"
    );
    let mut other_owner = file.clone();
    other_owner.owner = Owner::Object([5; 32]);
    let as_other = open_two(sealed.clone(), &other_owner, &at).unwrap_err();
    assert_eq!(
        fault_of(&as_other),
        Some(SealFault::Tampered),
        "another object"
    );
    let mut salted = sealed.clone();
    salted[40] ^= 1;
    assert_eq!(
        tampered(salted, &at),
        Some(SealFault::Tampered),
        "a changed salt"
    );
    let header: [u8; 64] = sealed[..64].try_into().unwrap();
    let id = format_v2::key_id(&header).unwrap();
    assert_eq!(id, file.id);
    let other_keys = MemoryKeys::new().unwrap();
    assert!(matches!(
        other_keys.for_existing(&id),
        Err(PlaceError::Sealing(SealFault::KeyUnknown))
    ));
    let plain_file = b"not sealed at all, just bytes".repeat(4);
    assert_eq!(tampered(plain_file, &at), Some(SealFault::NotSealed));
}

/// Writes `plain` at `at` of `place` sealed in format 1 with `key`, as an older Smriti did.
fn old_copy(place: &FolderPlace, at: &Key, key: &SealKey, plain: &[u8]) {
    let (header, format) = FormatOne::sealing(key, [4; 19]);
    let mut source = plain;
    let mut reader = SealingReader::new(&mut source, header, Box::new(format));
    let _receipt = place.put_new(at, &mut reader).unwrap();
}

// covers: REQ-SEAL-009
#[test]
fn an_old_sealed_copy_is_read_and_new_copies_are_sealed_in_format_two() {
    let root = fresh_folder("migration");
    let folder = FolderPlace::create(&root, PlaceId([3; 16]), FolderSetup::new(1)).unwrap();
    let legacy = SealKey::from_bytes([7; 32]);
    let plain = b"a recording kept before format 2".repeat(3000);
    let old = Key::new("o/old").unwrap();
    old_copy(&folder, &old, &legacy, &plain);
    let raw = fs::read(root.join("o").join("old")).unwrap();
    assert!(raw.starts_with(MAGIC_V1));
    let keys: Arc<dyn FileKeys> = MemoryKeys::new().unwrap();
    let without = SealedPlace::new(
        FolderPlace::open(&root, FolderSetup::new(2)).unwrap(),
        keys.clone(),
    );
    assert!(matches!(
        without.get(&old),
        Err(PlaceError::Sealing(SealFault::WrongKey))
    ));
    let place = SealedPlace::new(folder, keys).with_legacy_key(legacy);
    let mut back = Vec::new();
    let _count = place.get(&old).unwrap().read_to_end(&mut back).unwrap();
    assert_eq!(back, plain, "the old copy reads back plain");
    assert_eq!(place.head(&old).unwrap().size, plain.len() as u64);
    let again = place.put_new(&old, &mut plain.as_slice());
    assert!(matches!(
        again,
        Err(PlaceError::Exists {
            same_bytes: true,
            ..
        })
    ));
    let new = Key::new("o/new").unwrap();
    let receipt = place.put_new(&new, &mut plain.as_slice()).unwrap();
    assert_eq!(receipt.sha256, crate::digest::sha256_bytes(&plain));
    let raw = fs::read(root.join("o").join("new")).unwrap();
    assert!(
        raw.starts_with(MAGIC_V2),
        "new copies are sealed in format 2"
    );
    let reader_only = SealedPlace::read_only_legacy(
        FolderPlace::open(&root, FolderSetup::new(3)).unwrap(),
        SealKey::from_bytes([7; 32]),
    );
    let refused = reader_only.put_new(&Key::new("o/more").unwrap(), &mut &b"x"[..]);
    assert!(matches!(
        refused,
        Err(PlaceError::Sealing(SealFault::NoDataKeys))
    ));
    fs::remove_dir_all(&root).unwrap();
}
