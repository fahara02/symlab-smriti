//! The key ledger: what happened to every seal key, kept in the archive's home and in no place
//! (a place must not carry the story of the key that opens it). One append-only text file;
//! each line is numbered from 1 without holes, carries the moment, and is closed by a checksum,
//! like the control log: `<seq> <ms> <event> #<16 hex>`. Every line is flushed before the call
//! returns. When read, a last line torn by a power cut is left out (and cut off before the next
//! append); a bad line followed by others is damage and is refused.
//!
//! Events: `created <key id>`, `escrowed <key id> <bundle sha256>`, `sealed <key id> <place>`,
//! `retired <key id>`, `shredded <key id>` (a place's own key, format 1); and for tenants'
//! key-encryption keys `tenant-key-created <tenant> <kek id>`, `rewrapped <tenant> <from kek>
//! <to kek> <count>` and `tenant-key-destroyed <tenant> <kek id>` (with `escrowed` and `retired`
//! as above), `data-key-destroyed <data key id> <object>` and `key-copy-left <data key id>
//! <place>` (a shelf that could not be reached when the key was destroyed); `key-copy-removed
//! <data key id> <place>` (taken off that shelf when the place came back),
//! `key-copy-unconfigured` and `copy-unconfigured <data key id> <place>` (a place no longer
//! configured that held a shelf, or a sealed copy), `configured-only <data key id>` (a key made
//! before places were tracked); and `places-tracked` once, then `shelf-place <place>` the first
//! time a shelf is written at a place, the durable record of every place that held one. Key ids
//! are the ids written in sealed files and bundles, never the keys. An archive with no sealed
//! place never writes it.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

use smriti_core::{PlaceId, fnv1a};
use smriti_store::{PlaceError, PlaceLocation, SealFault, SealKey, to_hex};

use crate::engine::Spot;
use crate::error::EngineError;
use crate::keyring::TenantName;

/// The ledger's file in the home folder.
pub const KEY_LEDGER_FILE: &str = "seal-keys.ledger";

/// A seal key's id, as written in sealed files and escrow bundles.
pub type KeyId = [u8; 8];

/// One event of a seal key's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyEvent {
    /// A key file was made.
    Created(KeyId),
    /// An escrow bundle of the key was written; the bundle's SHA-256.
    Escrowed {
        /// The key.
        key: KeyId,
        /// The SHA-256 of the bundle file.
        bundle: [u8; 32],
    },
    /// A place was opened sealed with the key (recorded once per key and place).
    Sealed {
        /// The key.
        key: KeyId,
        /// The place.
        place: PlaceId,
    },
    /// The key no longer seals new copies.
    Retired(KeyId),
    /// The key file (and its bundle, if named) was destroyed: what it sealed cannot be opened.
    Shredded(KeyId),
    /// A tenant's key-encryption key was made.
    TenantKeyCreated {
        /// The tenant.
        tenant: TenantName,
        /// The KEK.
        kek: KeyId,
    },
    /// A tenant's data keys wrapped under `from` were wrapped again under `to`.
    Rewrapped {
        /// The tenant.
        tenant: TenantName,
        /// The KEK they were wrapped under.
        from: KeyId,
        /// The KEK they are wrapped under now.
        to: KeyId,
        /// How many data keys.
        count: u64,
    },
    /// A tenant's KEK was destroyed: every data key it wrapped is lost.
    TenantKeyDestroyed {
        /// The tenant.
        tenant: TenantName,
        /// The KEK.
        kek: KeyId,
    },
    /// An object's data key was destroyed: no copy of the object opens again.
    DataKeyDestroyed {
        /// The data key's id.
        key: [u8; 16],
        /// The object.
        object: [u8; 32],
    },
    /// The key shelf of a place could not be reached when a data key was destroyed: a wrapped
    /// copy of the key is left there.
    KeyCopyLeft {
        /// The data key's id.
        key: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// The copy left at a place was taken off its shelf when the place came back.
    KeyCopyRemoved {
        /// The data key's id.
        key: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// A place no longer configured held a shelf when a data key was destroyed.
    KeyCopyUnconfigured {
        /// The data key's id.
        key: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// A place no longer configured held a sealed copy when its data key was destroyed.
    CopyUnconfigured {
        /// The data key's id.
        key: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// The destroyed data key was made before places were tracked.
    ConfiguredOnly {
        /// The data key's id.
        key: [u8; 16],
    },
    /// From here on, every place that holds a shelf is recorded.
    PlacesTracked,
    /// A shelf was written at this place for the first time.
    ShelfPlace {
        /// The place.
        place: PlaceId,
    },
}

/// One line of the ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LedgerLine {
    /// Its number, from 1.
    pub seq: u64,
    /// The moment, in milliseconds since 1970.
    pub at_ms: u64,
    /// What happened.
    pub event: KeyEvent,
}

/// The ledger's words for an event.
fn body(event: &KeyEvent) -> String {
    match event {
        KeyEvent::Created(key) => format!("created {}", to_hex(key)),
        KeyEvent::Escrowed { key, bundle } => {
            format!("escrowed {} {}", to_hex(key), to_hex(bundle))
        }
        KeyEvent::Sealed { key, place } => format!("sealed {} {}", to_hex(key), to_hex(&place.0)),
        KeyEvent::Retired(key) => format!("retired {}", to_hex(key)),
        KeyEvent::Shredded(key) => format!("shredded {}", to_hex(key)),
        KeyEvent::TenantKeyCreated { tenant, kek } => {
            format!("tenant-key-created {tenant} {}", to_hex(kek))
        }
        KeyEvent::Rewrapped {
            tenant,
            from,
            to,
            count,
        } => format!("rewrapped {tenant} {} {} {count}", to_hex(from), to_hex(to)),
        KeyEvent::TenantKeyDestroyed { tenant, kek } => {
            format!("tenant-key-destroyed {tenant} {}", to_hex(kek))
        }
        KeyEvent::DataKeyDestroyed { key, object } => {
            format!("data-key-destroyed {} {}", to_hex(key), to_hex(object))
        }
        KeyEvent::KeyCopyLeft { key, place } => key_place("key-copy-left", key, place),
        KeyEvent::KeyCopyRemoved { key, place } => key_place("key-copy-removed", key, place),
        KeyEvent::KeyCopyUnconfigured { key, place } => {
            key_place("key-copy-unconfigured", key, place)
        }
        KeyEvent::CopyUnconfigured { key, place } => key_place("copy-unconfigured", key, place),
        KeyEvent::ConfiguredOnly { key } => format!("configured-only {}", to_hex(key)),
        KeyEvent::PlacesTracked => "places-tracked".to_owned(),
        KeyEvent::ShelfPlace { place } => format!("shelf-place {}", to_hex(&place.0)),
    }
}

/// `<tag> <data key id> <place>`.
fn key_place(tag: &str, key: &[u8; 16], place: &PlaceId) -> String {
    format!("{tag} {} {}", to_hex(key), to_hex(&place.0))
}

/// The text of a line, its line end included.
pub fn encode_line(line: &LedgerLine) -> String {
    let text = format!("{} {} {}", line.seq, line.at_ms, body(&line.event));
    format!("{text} #{:016x}\n", fnv1a(text.as_bytes()))
}

/// The line in `text` (without its line end), or none when it does not read or check.
pub fn decode_line(text: &str) -> Option<LedgerLine> {
    let (text, sum) = text.rsplit_once(" #")?;
    if sum != format!("{:016x}", fnv1a(text.as_bytes())) {
        return None;
    }
    let words: Vec<&str> = text.split(' ').collect();
    let (seq, at_ms, event) = match words.as_slice() {
        [seq, at, tag, rest @ ..] => (seq.parse().ok()?, at.parse().ok()?, event_of(tag, rest)?),
        _ => return None,
    };
    Some(LedgerLine { seq, at_ms, event })
}

/// The event named by `tag` with its fields.
fn event_of(tag: &str, fields: &[&str]) -> Option<KeyEvent> {
    match (tag, fields) {
        ("created", [key]) => Some(KeyEvent::Created(hex(key)?)),
        ("escrowed", [key, bundle]) => Some(KeyEvent::Escrowed {
            key: hex(key)?,
            bundle: hex(bundle)?,
        }),
        ("sealed", [key, place]) => Some(KeyEvent::Sealed {
            key: hex(key)?,
            place: PlaceId(hex(place)?),
        }),
        ("retired", [key]) => Some(KeyEvent::Retired(hex(key)?)),
        ("shredded", [key]) => Some(KeyEvent::Shredded(hex(key)?)),
        _other => tenant_event_of(tag, fields),
    }
}

/// The events of tenants' keys and of data keys.
fn tenant_event_of(tag: &str, fields: &[&str]) -> Option<KeyEvent> {
    match (tag, fields) {
        ("tenant-key-created", [tenant, kek]) => Some(KeyEvent::TenantKeyCreated {
            tenant: TenantName::new(tenant)?,
            kek: hex(kek)?,
        }),
        ("rewrapped", [tenant, from, to, count]) => Some(KeyEvent::Rewrapped {
            tenant: TenantName::new(tenant)?,
            from: hex(from)?,
            to: hex(to)?,
            count: count.parse().ok()?,
        }),
        ("tenant-key-destroyed", [tenant, kek]) => Some(KeyEvent::TenantKeyDestroyed {
            tenant: TenantName::new(tenant)?,
            kek: hex(kek)?,
        }),
        ("data-key-destroyed", [key, object]) => Some(KeyEvent::DataKeyDestroyed {
            key: hex(key)?,
            object: hex(object)?,
        }),
        ("key-copy-left", [key, place]) => Some(KeyEvent::KeyCopyLeft {
            key: hex(key)?,
            place: PlaceId(hex(place)?),
        }),
        _other => place_event_of(tag, fields),
    }
}

/// The events of shelves and copies at places.
fn place_event_of(tag: &str, fields: &[&str]) -> Option<KeyEvent> {
    match (tag, fields) {
        ("key-copy-removed", [key, place]) => Some(KeyEvent::KeyCopyRemoved {
            key: hex(key)?,
            place: PlaceId(hex(place)?),
        }),
        ("key-copy-unconfigured", [key, place]) => Some(KeyEvent::KeyCopyUnconfigured {
            key: hex(key)?,
            place: PlaceId(hex(place)?),
        }),
        ("copy-unconfigured", [key, place]) => Some(KeyEvent::CopyUnconfigured {
            key: hex(key)?,
            place: PlaceId(hex(place)?),
        }),
        ("configured-only", [key]) => Some(KeyEvent::ConfiguredOnly { key: hex(key)? }),
        ("places-tracked", []) => Some(KeyEvent::PlacesTracked),
        ("shelf-place", [place]) => Some(KeyEvent::ShelfPlace {
            place: PlaceId(hex(place)?),
        }),
        _other => None,
    }
}

/// Exactly `2 * N` hexadecimal digits.
fn hex<const N: usize>(digits: &str) -> Option<[u8; N]> {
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

fn damaged(line: u64) -> EngineError {
    let message = format!("line {line} of the key ledger is damaged");
    EngineError::home("read key ledger")(io::Error::new(ErrorKind::InvalidData, message))
}

/// The lines of the ledger's bytes and the length of its whole good lines.
fn parse(bytes: &[u8]) -> Result<(Vec<LedgerLine>, usize), EngineError> {
    let text = text_of(bytes)?;
    let mut lines = Vec::new();
    let mut good = 0_usize;
    let mut parts = text.split_inclusive('\n').peekable();
    let mut number = 0_u64;
    while let Some(part) = parts.next() {
        number = number.saturating_add(1);
        let read = part
            .strip_suffix('\n')
            .and_then(decode_line)
            .filter(|line| line.seq == number);
        match read {
            Some(line) => lines.push(line),
            None if parts.peek().is_none() => break,
            None => return Err(damaged(number)),
        }
        good = good.saturating_add(part.len());
    }
    Ok((lines, good))
}

/// The bytes as text: bytes that are not text are a torn tail when no whole line follows them.
fn text_of(bytes: &[u8]) -> Result<&str, EngineError> {
    let error = match std::str::from_utf8(bytes) {
        Ok(text) => return Ok(text),
        Err(error) => error,
    };
    let (valid, rest) = bytes
        .split_at_checked(error.valid_up_to())
        .unwrap_or((&[], bytes));
    if rest.contains(&b'\n') {
        return Err(damaged(0));
    }
    Ok(std::str::from_utf8(valid).unwrap_or(""))
}

/// Every whole line of the ledger in `home`; none when there is no ledger.
pub fn read_key_ledger(home: &Path) -> Result<Vec<LedgerLine>, EngineError> {
    read_file(&home.join(KEY_LEDGER_FILE)).map(|(lines, _good, _length)| lines)
}

/// The lines, the length of the good part and the file's length.
fn read_file(path: &Path) -> Result<(Vec<LedgerLine>, usize, usize), EngineError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(EngineError::home("read key ledger")(error)),
    };
    let (lines, good) = parse(&bytes)?;
    Ok((lines, good, bytes.len()))
}

/// Appends `event` at `at_ms` to the ledger in `home` and flushes it, first cutting off a last
/// line a crash tore. The line written comes back.
pub fn append_key_event(
    home: &Path,
    at_ms: u64,
    event: KeyEvent,
) -> Result<LedgerLine, EngineError> {
    fs::create_dir_all(home).map_err(EngineError::home("create home"))?;
    let path = home.join(KEY_LEDGER_FILE);
    let (lines, good, length) = read_file(&path)?;
    if length > good {
        cut(&path, good)?;
    }
    let seq = lines.last().map_or(1, |line| line.seq.saturating_add(1));
    let line = LedgerLine { seq, at_ms, event };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(EngineError::home("open key ledger"))?;
    file.write_all(encode_line(&line).as_bytes())
        .and_then(|()| file.sync_data())
        .map_err(EngineError::home("append key ledger"))?;
    if seq == 1 {
        // A folder cannot be opened for a flush on every system; the line stands either way.
        let _synced = File::open(home).and_then(|folder| folder.sync_all());
    }
    Ok(line)
}

/// Cuts the file at `path` to its first `length` bytes, through a handle with write access.
fn cut(path: &Path, length: usize) -> Result<(), EngineError> {
    let length = u64::try_from(length).unwrap_or(u64::MAX);
    let file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(EngineError::home("cut key ledger"))?;
    file.set_len(length)
        .and_then(|()| file.sync_all())
        .map_err(EngineError::home("cut key ledger"))
}

/// Records `sealed` for every sealed place whose key and place the ledger does not hold yet:
/// the place's own old key when it has one, else the archive's current KEK `archive_kek`.
/// Writes nothing when no place is sealed.
pub(crate) fn record_sealed(
    home: &Path,
    at_ms: u64,
    spots: &[Spot],
    archive_kek: Option<KeyId>,
) -> Result<(), EngineError> {
    let sealed: Vec<KeyEvent> = spots
        .iter()
        .filter(|spot| spot.store.is_sealed())
        .filter_map(|spot| {
            let key = spot.store.legacy_key_id().or(archive_kek)?;
            let place = spot.spec.id;
            Some(KeyEvent::Sealed { key, place })
        })
        .collect();
    if sealed.is_empty() {
        return Ok(());
    }
    let known = read_key_ledger(home)?;
    for event in sealed {
        if !known.iter().any(|line| line.event == event) {
            let _line = append_key_event(home, at_ms, event)?;
        }
    }
    Ok(())
}

/// Crypto-shredding, the first part: destroys the key file at `key_file` and, when named, the
/// escrow bundle at `escrow` (which must hold the same key), each overwritten with zeros,
/// flushed and removed, then records `shredded` in the ledger in `home`. Every copy sealed with
/// the key can no longer be opened. The key's id comes back.
///
/// Overwriting is best effort: a disk that keeps old blocks (flash, a copy-on-write file
/// system, a backup of the file) may still hold the bytes; only the destruction of every
/// copy of the key, its bundles included, shreds.
pub fn shred_key(
    home: &Path,
    key_file: &Path,
    escrow: Option<&Path>,
    at_ms: u64,
) -> Result<KeyId, EngineError> {
    let sealing = |operation: &'static str| {
        move |error: PlaceError| EngineError::home(operation)(io::Error::other(error))
    };
    let key = SealKey::load(key_file, PlaceLocation::Remote)
        .map_err(sealing("read key file to shred"))?;
    if let Some(bundle) = escrow {
        let named = smriti_store::escrow_key_id(bundle).map_err(sealing("read escrow bundle"))?;
        if named != key.id() {
            let mismatch = PlaceError::Sealing(SealFault::EscrowMismatch);
            return Err(sealing("shred escrow bundle")(mismatch));
        }
        wipe(bundle)?;
    }
    wipe(key_file)?;
    let _line = append_key_event(home, at_ms, KeyEvent::Shredded(key.id()))?;
    Ok(key.id())
}

/// Overwrites the file at `path` with zeros, flushes it, and removes it.
pub(crate) fn wipe(path: &Path) -> Result<(), EngineError> {
    let length = fs::metadata(path)
        .map_err(EngineError::home("measure file to shred"))?
        .len();
    let zeros = vec![0_u8; usize::try_from(length).unwrap_or(0)];
    let mut file = OpenOptions::new()
        .write(true)
        .open(path)
        .map_err(EngineError::home("open file to shred"))?;
    file.write_all(&zeros)
        .and_then(|()| file.sync_all())
        .map_err(EngineError::home("overwrite file to shred"))?;
    drop(file);
    fs::remove_file(path).map_err(EngineError::home("remove shredded file"))
}

#[cfg(test)]
#[allow(clippy::too_many_lines)]
mod tests {
    use super::*;

    // covers: REQ-ENGINE-015, REQ-ENGINE-020
    #[test]
    fn every_event_reads_back_and_a_changed_byte_is_seen() {
        let events = [
            KeyEvent::Created([1; 8]),
            KeyEvent::Escrowed {
                key: [1; 8],
                bundle: [2; 32],
            },
            KeyEvent::Sealed {
                key: [1; 8],
                place: PlaceId([3; 16]),
            },
            KeyEvent::Retired([1; 8]),
            KeyEvent::Shredded([1; 8]),
            KeyEvent::TenantKeyCreated {
                tenant: TenantName::archive(),
                kek: [4; 8],
            },
            KeyEvent::Rewrapped {
                tenant: TenantName::new("office").unwrap(),
                from: [4; 8],
                to: [5; 8],
                count: 12,
            },
            KeyEvent::TenantKeyDestroyed {
                tenant: TenantName::new("office").unwrap(),
                kek: [5; 8],
            },
            KeyEvent::DataKeyDestroyed {
                key: [6; 16],
                object: [7; 32],
            },
            KeyEvent::KeyCopyLeft {
                key: [6; 16],
                place: PlaceId([8; 16]),
            },
            KeyEvent::KeyCopyRemoved {
                key: [6; 16],
                place: PlaceId([8; 16]),
            },
            KeyEvent::KeyCopyUnconfigured {
                key: [6; 16],
                place: PlaceId([9; 16]),
            },
            KeyEvent::CopyUnconfigured {
                key: [6; 16],
                place: PlaceId([9; 16]),
            },
            KeyEvent::ConfiguredOnly { key: [6; 16] },
            KeyEvent::PlacesTracked,
            KeyEvent::ShelfPlace {
                place: PlaceId([9; 16]),
            },
        ];
        for (seq, event) in (1..).zip(events) {
            let line = LedgerLine {
                seq,
                at_ms: 1_000,
                event,
            };
            let text = encode_line(&line);
            assert_eq!(decode_line(text.trim_end()), Some(line));
            let changed = text.replacen("1000", "1001", 1);
            assert_eq!(decode_line(changed.trim_end()), None);
        }
    }
}
