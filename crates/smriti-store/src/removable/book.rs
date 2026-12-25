//! The manifest's log on the volume, open for appending: each change is one line, written and
//! flushed before the write or removal it records is reported done.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use super::error::VolumeError;
use super::manifest::{Manifest, ManifestEntry, ReadLog, added_line, removed_line};
use crate::key::Key;

/// The log, folded, and the file it is appended to.
pub struct Book {
    manifest: Manifest,
    file: File,
    /// The length of the log's whole lines; a line cut short after it is cut off first.
    whole_bytes: u64,
    /// The length of the file as it stands.
    file_bytes: u64,
}

impl Book {
    /// Opens the log at `path` and folds it. Writes nothing.
    pub fn open(path: &Path, entries_max: u64) -> Result<Book, VolumeError> {
        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .open(path)
            .map_err(VolumeError::io("open manifest"))?;
        let mut bytes = Vec::new();
        let file_bytes = file
            .read_to_end(&mut bytes)
            .map_err(VolumeError::io("read manifest"))?;
        let read =
            Manifest::decode(&bytes, entries_max).map_err(VolumeError::ManifestUnreadable)?;
        Ok(Book {
            manifest: read.manifest,
            file,
            whole_bytes: read.whole_bytes,
            file_bytes: u64::try_from(file_bytes).unwrap_or(u64::MAX),
        })
    }

    /// The manifest as it stands.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// Lists a file: its line is appended and flushed.
    pub fn added(&mut self, key: &Key, entry: ManifestEntry) -> Result<(), VolumeError> {
        self.append(&added_line(key, &entry))?;
        self.manifest.insert(key.clone(), entry);
        Ok(())
    }

    /// Forgets a file, if it is listed: its line is appended and flushed.
    pub fn removed(&mut self, key: &Key) -> Result<(), VolumeError> {
        if self.manifest.get(key).is_none() {
            return Ok(());
        }
        self.append(&removed_line(key))?;
        let _listed = self.manifest.remove(key);
        Ok(())
    }

    /// Appends one line and flushes it, first cutting off a line a crash cut short.
    fn append(&mut self, line: &str) -> Result<(), VolumeError> {
        if self.file_bytes > self.whole_bytes {
            self.file
                .set_len(self.whole_bytes)
                .map_err(VolumeError::io("cut manifest"))?;
            self.file_bytes = self.whole_bytes;
        }
        // Until the line is whole and flushed, the file's tail is not known to be whole.
        self.file_bytes = u64::MAX;
        self.file
            .write_all(line.as_bytes())
            .map_err(VolumeError::io("append manifest"))?;
        self.file
            .sync_data()
            .map_err(VolumeError::io("sync manifest"))?;
        let length = u64::try_from(line.len()).unwrap_or(u64::MAX);
        self.whole_bytes = self.whole_bytes.saturating_add(length);
        self.file_bytes = self.whole_bytes;
        Ok(())
    }
}

/// Reads and folds the log at `path` without opening it for writing.
pub fn read_log(path: &Path, entries_max: u64) -> Result<ReadLog, VolumeError> {
    let mut bytes = Vec::new();
    let _count = File::open(path)
        .and_then(|mut file| file.read_to_end(&mut bytes))
        .map_err(VolumeError::io("read manifest"))?;
    Manifest::decode(&bytes, entries_max).map_err(VolumeError::ManifestUnreadable)
}
