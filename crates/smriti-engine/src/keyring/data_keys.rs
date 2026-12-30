//! The data-key store in the home: one small text file per data key, never at a place.
//!
//! ```text
//! data-keys/<first byte of id, hex>/<id hex>.dk     the entry
//! data-keys/objects/<first byte, hex>/<object hex>  the id of the object's data key
//! data-keys/archive                                 the id of the bookkeeping data key
//! ```
//!
//! An entry is, line by line: `smriti-data-key 1`, `tenant <name>`, `owner object <64 hex>` or
//! `owner archive`, `kek <16 hex>`, `wrapped <80 hex>` (AES-KW of the key under that KEK) and
//! `created <ms>`. Entries are written create-only and synced; a rewrap writes the entry anew
//! beside it and renames it over the old one. Destroying a data key overwrites its entry with
//! zeros and removes it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

use smriti_store::{DataKeyId, Owner, WRAPPED_KEY_BYTES, to_hex};

use super::tenant::TenantName;
use crate::key_ledger::KeyId;

/// The folder of the data-key store in the home.
pub const DATA_KEYS_FOLDER: &str = "data-keys";
/// The first line of an entry.
const ENTRY_HEADER: &str = "smriti-data-key 1";
/// The longest entry read.
const ENTRY_BYTES_MAX: u64 = 1_024;

/// One data key as the home keeps it: wrapped, never in clear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its id, written in every file it seals.
    pub id: DataKeyId,
    /// The tenant whose KEK wraps it.
    pub tenant: TenantName,
    /// Whose files it seals.
    pub owner: Owner,
    /// The KEK it is wrapped under.
    pub kek: KeyId,
    /// The key wrapped by AES-KW.
    pub wrapped: [u8; WRAPPED_KEY_BYTES],
    /// When it was made, in milliseconds since 1970.
    pub created_ms: u64,
}

impl Entry {
    fn text(&self) -> String {
        let owner = match self.owner {
            Owner::Object(object) => format!("object {}", to_hex(&object)),
            Owner::Archive => "archive".to_owned(),
        };
        format!(
            "{ENTRY_HEADER}\ntenant {}\nowner {owner}\nkek {}\nwrapped {}\ncreated {}\n",
            self.tenant,
            to_hex(&self.kek),
            to_hex(&self.wrapped),
            self.created_ms
        )
    }

    /// The entry in `text`, named `id`, read strictly.
    fn parse(id: DataKeyId, text: &str) -> Option<Entry> {
        let lines: Vec<&str> = text.lines().collect();
        let [header, tenant, owner, kek, wrapped, created] = lines.as_slice() else {
            return None;
        };
        if *header != ENTRY_HEADER {
            return None;
        }
        let owner = match owner.strip_prefix("owner ")? {
            "archive" => Owner::Archive,
            other => Owner::Object(hex(other.strip_prefix("object ")?)?),
        };
        Some(Entry {
            id,
            tenant: TenantName::new(tenant.strip_prefix("tenant ")?)?,
            owner,
            kek: hex(kek.strip_prefix("kek ")?)?,
            wrapped: hex(wrapped.strip_prefix("wrapped ")?)?,
            created_ms: created.strip_prefix("created ")?.parse().ok()?,
        })
    }
}

/// Exactly `2 * N` hexadecimal digits.
pub(crate) fn hex<const N: usize>(digits: &str) -> Option<[u8; N]> {
    let (pairs, rest) = digits.as_bytes().as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let mut bytes = [0_u8; N];
    for (slot, pair) in bytes.iter_mut().zip(pairs) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

fn damaged(what: &str) -> io::Error {
    io::Error::new(
        ErrorKind::InvalidData,
        format!("{what} in the data-key store is damaged"),
    )
}

/// The file of entry `id`.
pub fn entry_path(home: &Path, id: &DataKeyId) -> PathBuf {
    let hex = id.as_hex();
    let fan = hex.get(..2).unwrap_or("00").to_owned();
    home.join(DATA_KEYS_FOLDER)
        .join(fan)
        .join(format!("{hex}.dk"))
}

/// The file naming the data key of `object`.
pub fn object_path(home: &Path, object: &[u8; 32]) -> PathBuf {
    let hex = to_hex(object);
    let fan = hex.get(..2).unwrap_or("00").to_owned();
    home.join(DATA_KEYS_FOLDER)
        .join("objects")
        .join(fan)
        .join(hex)
}

/// The file of the ciphertext digests of `object`'s sealed copies, one line per copy written:
/// `<place hex> <sha256 of the sealed bytes>`.
pub fn copies_path(home: &Path, object: &[u8; 32]) -> PathBuf {
    let hex = to_hex(object);
    let fan = hex.get(..2).unwrap_or("00").to_owned();
    home.join(DATA_KEYS_FOLDER)
        .join("copies")
        .join(fan)
        .join(hex)
}

/// Appends a sealed copy's ciphertext digest to `object`'s file, synced.
pub fn append_copy(
    home: &Path,
    object: &[u8; 32],
    place: &[u8; 16],
    digest: &[u8; 32],
) -> io::Result<()> {
    let path = copies_path(home, object);
    let folder = path.parent().ok_or_else(|| damaged("a path"))?;
    fs::create_dir_all(folder)?;
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(format!("{} {}\n", to_hex(place), to_hex(digest)).as_bytes())?;
    file.sync_data()
}

/// The ciphertext digests recorded for `object`: place, then digest, in the order written.
pub fn read_copies(home: &Path, object: &[u8; 32]) -> io::Result<Vec<super::CopyDigest>> {
    let text = match fs::read_to_string(copies_path(home, object)) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    Ok(text
        .lines()
        .filter_map(|line| {
            let (place, digest) = line.split_once(' ')?;
            Some((hex(place)?, hex(digest)?))
        })
        .collect())
}

/// The file naming the bookkeeping data key.
pub fn archive_path(home: &Path) -> PathBuf {
    home.join(DATA_KEYS_FOLDER).join("archive")
}

/// The text of the file at `path`; none when it is not there.
fn read_small(path: &Path) -> io::Result<Option<String>> {
    use std::io::Read;
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    let _count = file.take(ENTRY_BYTES_MAX).read_to_string(&mut text)?;
    Ok(Some(text))
}

/// The entry `id`; none when the home has none of that id.
pub fn read_entry(home: &Path, id: &DataKeyId) -> io::Result<Option<Entry>> {
    let Some(text) = read_small(&entry_path(home, id))? else {
        return Ok(None);
    };
    Entry::parse(*id, &text)
        .map(Some)
        .ok_or_else(|| damaged("an entry"))
}

/// The id named by the pointer file at `path` (an object's, or the bookkeeping's).
pub fn read_pointer(path: &Path) -> io::Result<Option<DataKeyId>> {
    let Some(text) = read_small(path)? else {
        return Ok(None);
    };
    hex(text.trim_end())
        .map(|id| Some(DataKeyId(id)))
        .ok_or_else(|| damaged("a pointer"))
}

/// Writes `bytes` to a new file at `path`, its folders made, synced with its folder.
fn create_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().ok_or_else(|| damaged("a path"))?;
    fs::create_dir_all(folder)?;
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    // A folder cannot be opened for a flush on every system; the file stands either way.
    let _synced = File::open(folder).and_then(|folder| folder.sync_all());
    Ok(())
}

/// Writes a new entry, then the pointer at `pointer` that names it: create-only, synced. An
/// entry without its pointer (a crash between) is never used and does no harm.
pub fn write_new(home: &Path, entry: &Entry, pointer: &Path) -> io::Result<()> {
    create_synced(&entry_path(home, &entry.id), entry.text().as_bytes())?;
    create_synced(pointer, format!("{}\n", entry.id.as_hex()).as_bytes())
}

/// Writes `entry` over its old file: beside it first, synced, then renamed over it.
pub fn replace(home: &Path, entry: &Entry) -> io::Result<()> {
    let path = entry_path(home, &entry.id);
    let fresh = path.with_extension("dk.new");
    let _gone = fs::remove_file(&fresh);
    create_synced(&fresh, entry.text().as_bytes())?;
    fs::rename(&fresh, &path)
}

/// Every entry of the store, in no order; for rewraps, shredding a tenant and listings.
pub fn all_entries(home: &Path) -> io::Result<Vec<Entry>> {
    let root = home.join(DATA_KEYS_FOLDER);
    let mut entries = Vec::new();
    let fans = match fs::read_dir(&root) {
        Ok(fans) => fans,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(entries),
        Err(error) => return Err(error),
    };
    for fan in fans {
        let fan = fan?.path();
        let skipped = fan
            .file_name()
            .is_some_and(|name| name == "objects" || name == "copies");
        if fan.is_dir() && !skipped {
            entries.extend(entries_in(&fan)?);
        }
    }
    Ok(entries)
}

/// The entries in one fan-out folder.
fn entries_in(fan: &Path) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for file in fs::read_dir(fan)? {
        let path = file?.path();
        let id = path
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".dk"))
            .and_then(hex::<16>);
        if let Some(id) = id {
            let entry = read_entry_at(&path, DataKeyId(id))?;
            entries.extend(entry);
        }
    }
    Ok(entries)
}

fn read_entry_at(path: &Path, id: DataKeyId) -> io::Result<Option<Entry>> {
    let Some(text) = read_small(path)? else {
        return Ok(None);
    };
    Entry::parse(id, &text)
        .map(Some)
        .ok_or_else(|| damaged("an entry"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_reads_back_strictly() {
        let entry = Entry {
            id: DataKeyId([1; 16]),
            tenant: TenantName::new("office").unwrap(),
            owner: Owner::Object([2; 32]),
            kek: [3; 8],
            wrapped: [4; WRAPPED_KEY_BYTES],
            created_ms: 99,
        };
        let text = entry.text();
        assert_eq!(Entry::parse(entry.id, &text), Some(entry));
        let archive = Entry {
            owner: Owner::Archive,
            ..entry
        };
        assert_eq!(Entry::parse(entry.id, &archive.text()), Some(archive));
        assert!(Entry::parse(entry.id, &text.replace("kek 03", "kek 3")).is_none());
        assert!(Entry::parse(entry.id, &format!("{text}more\n")).is_none());
    }
}
