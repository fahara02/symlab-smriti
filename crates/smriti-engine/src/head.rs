//! The journal's head, anchored outside the archive: a small file at a path the host chooses,
//! beside the archive and not inside any place, holding the number, writer and hash of the
//! latest record. A journal that lost its newest records, or a journal of another archive put
//! in its place, no longer reaches the head, and opening is refused (see `anchor`).
//!
//! The file is replaced whole (written beside, flushed, renamed) after every commit. A crash
//! between a commit and the head's write leaves the journal ahead of the head, never behind.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use smriti_core::{EventKind, PlaceId, RecordHash, RecordNo, SealedRecord, Step};
use smriti_store::{FolderPlace, FolderSetup, Place, PlaceError, to_hex};

use crate::config::PlaceSpec;
use crate::engine::as_place;
use crate::error::EngineError;
use crate::ids::Sha256Chain;
use crate::journal::{self, RecordName};

/// The first line of a head file; the number is the format's version.
pub const HEAD_HEADER: &str = "smriti-journal-head 1";
/// The longest head file read, in bytes.
const HEAD_BYTES_MAX: u64 = 4_096;
/// The instance number places are opened with to read their journals: nothing is held.
const READ_INSTANCE: u64 = 0;

/// One record named by its number, writer and hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeadMark {
    /// The record's number.
    pub number: RecordNo,
    /// Its writer.
    pub writer: PlaceId,
    /// Its hash.
    pub hash: RecordHash,
}

/// What a head file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadRead {
    /// No file at the path.
    Absent,
    /// A file that is not a head file (torn, edited, of another format).
    Unreadable,
    /// The latest record the archive committed.
    Mark(HeadMark),
}

/// The head file at a path the host chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeadFile {
    path: PathBuf,
}

impl HeadFile {
    /// The head file at `path`. Nothing is read or written yet.
    pub fn new(path: &Path) -> HeadFile {
        HeadFile {
            path: path.to_path_buf(),
        }
    }

    /// Its path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// True when something lies at the path: a sign that a journal existed.
    pub fn exists(&self) -> bool {
        fs::symlink_metadata(&self.path).is_ok()
    }

    /// Reads the file.
    pub fn read(&self) -> Result<HeadRead, EngineError> {
        let text = match fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(HeadRead::Absent),
            Err(error) => return Err(EngineError::home("read head")(error)),
        };
        let fits = u64::try_from(text.len()).is_ok_and(|length| length <= HEAD_BYTES_MAX);
        let parsed = std::str::from_utf8(&text)
            .ok()
            .filter(|_| fits)
            .and_then(parse);
        Ok(parsed.map_or(HeadRead::Unreadable, HeadRead::Mark))
    }

    /// Writes `mark`, replacing the file whole.
    pub fn write(&self, mark: &HeadMark) -> Result<(), EngineError> {
        let text = format_mark(mark);
        crate::home::replace_file(&self.path, &mut |out: &mut dyn Write| {
            out.write_all(text.as_bytes())
        })
    }

    /// Removes the file, for an archive whose journal a person accepted as empty.
    pub fn remove(&self) -> Result<(), EngineError> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(EngineError::home("remove head")(error)),
        }
    }
}

/// The canonical text of a mark.
fn format_mark(mark: &HeadMark) -> String {
    format!(
        "{HEAD_HEADER}\nnumber {}\nwriter {}\nhash {}\n",
        mark.number.0,
        to_hex(&mark.writer.0),
        to_hex(&mark.hash.0)
    )
}

/// The mark of a head file's text, only if it is the canonical text of one.
fn parse(text: &str) -> Option<HeadMark> {
    let mut lines = text.lines();
    let header = lines.next()?;
    let number = lines.next()?.strip_prefix("number ")?.parse::<u64>().ok()?;
    let writer = smriti_store::PlaceId::from_hex(lines.next()?.strip_prefix("writer ")?)?;
    let hash = hash_from_hex(lines.next()?.strip_prefix("hash ")?)?;
    let mark = HeadMark {
        number: RecordNo(number),
        writer: PlaceId(writer.0),
        hash,
    };
    let canonical = header == HEAD_HEADER && format_mark(&mark) == text;
    canonical.then_some(mark)
}

/// A record hash from 64 lowercase hex digits.
fn hash_from_hex(text: &str) -> Option<RecordHash> {
    let low = smriti_store::PlaceId::from_hex(text.get(..32)?)?;
    let high = smriti_store::PlaceId::from_hex(text.get(32..)?)?;
    let mut bytes = [0_u8; 32];
    for (slot, byte) in bytes.iter_mut().zip(low.0.iter().chain(high.0.iter())) {
        *slot = *byte;
    }
    Some(RecordHash(bytes))
}

/// The newest record a step committed or replayed, with `own` as the committing writer, and
/// whether the step committed one.
pub fn newest_in(step: &Step, own: PlaceId) -> (Option<HeadMark>, bool) {
    let mut newest: Option<HeadMark> = None;
    let mut committed = false;
    for (mark, by_commit) in step
        .events
        .iter()
        .filter_map(|event| mark_of(&event.kind, own))
    {
        committed = committed || by_commit;
        newest = newest.max(Some(mark));
    }
    (newest, committed)
}

/// The record an event names, and whether it is a commit; none for other events.
fn mark_of(kind: &EventKind, own: PlaceId) -> Option<(HeadMark, bool)> {
    if let EventKind::Committed { number, hash, .. } = kind {
        let mark = HeadMark {
            number: *number,
            writer: own,
            hash: *hash,
        };
        return Some((mark, true));
    }
    if let EventKind::Replayed {
        number,
        writer,
        hash,
        ..
    } = kind
    {
        let mark = HeadMark {
            number: *number,
            writer: *writer,
            hash: *hash,
        };
        return Some((mark, false));
    }
    None
}

/// The journal at the configured places, read without writing: the names of every record and
/// the places, for reading records.
pub struct JournalView {
    folders: Vec<FolderPlace>,
    names: std::collections::BTreeMap<RecordName, Vec<usize>>,
}

impl JournalView {
    /// Lists the journals of the places that are places already; a folder that is not one
    /// yet has no journal.
    pub fn open(places: &[PlaceSpec]) -> Result<JournalView, EngineError> {
        let mut folders = Vec::new();
        for spec in places.iter().filter(|spec| spec.root.exists()) {
            match FolderPlace::open(&spec.root, FolderSetup::new(READ_INSTANCE)) {
                Ok(folder) => folders.push(folder),
                Err(PlaceError::NotAPlace | PlaceError::NotFound(_)) => {}
                Err(error) => {
                    return Err(EngineError::Place {
                        place: spec.id,
                        error,
                    });
                }
            }
        }
        let readers: Vec<&dyn Place> = folders.iter().map(as_place).collect();
        let names = journal::holdings(&readers).map_err(EngineError::Journal)?;
        Ok(JournalView { folders, names })
    }

    /// The sound record named (number, writer), from the first place whose reading is sound.
    pub fn sound(&self, name: RecordName) -> Option<SealedRecord> {
        let holders = self.names.get(&name)?;
        let key = journal::record_key(RecordNo(name.0), PlaceId(name.1)).ok()?;
        holders
            .iter()
            .filter_map(|position| self.folders.get(*position))
            .filter_map(|folder| journal::read_record(as_place(folder), &key))
            .find_map(|bytes| SealedRecord::from_bytes(&bytes, &Sha256Chain).ok())
    }

    /// The newest record with a sound reading: a torn last record is passed over, as the
    /// merge passes it over.
    pub fn newest(&self) -> Option<HeadMark> {
        self.names.keys().rev().find_map(|name| {
            let sealed = self.sound(*name)?;
            Some(HeadMark {
                number: sealed.record.number,
                writer: sealed.record.writer,
                hash: sealed.hash,
            })
        })
    }
}
