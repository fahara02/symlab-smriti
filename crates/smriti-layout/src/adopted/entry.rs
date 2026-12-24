//! Reading one file of an adopted tree: its whole-file SHA-256, its manifest (bounded, parsed as
//! JSON), the stated whole-file hash, and the sender's own hash with its optional check. Files are
//! only ever opened for reading.

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;

use serde_json::Value;
use smriti_store::copy_hashing;

use super::{
    AdoptConfig, AdoptedEntry, DigestCheck, ForeignCheck, ForeignDigestChecker, ManifestRead,
};
use crate::object_id::{ForeignDigest, ObjectId};

/// The group folder being read.
pub struct GroupFolder<'a> {
    /// Its path.
    pub folder: PathBuf,
    /// Its source's name.
    pub source: &'a str,
    /// Its name.
    pub group: &'a str,
}

/// Reads entries by one configuration and an optional checker.
pub struct Reader<'a> {
    /// The configuration.
    pub config: &'a AdoptConfig,
    /// The checker of the sender's hashes, if given.
    pub checker: Option<&'a dyn ForeignDigestChecker>,
}

impl Reader<'_> {
    /// Reads the file `name` of `group` and, if `has_manifest`, its manifest.
    pub fn read_entry(
        &self,
        group: &GroupFolder<'_>,
        name: &str,
        has_manifest: bool,
    ) -> io::Result<AdoptedEntry> {
        let path = group.folder.join(name);
        let mut file = File::open(&path)?;
        let (size, digest) = copy_hashing(&mut file, &mut io::sink(), self.config.buffer_bytes)?;
        let id = ObjectId(digest);
        let (manifest, value) = if has_manifest {
            let manifest_path = group
                .folder
                .join(format!("{name}{}", self.config.manifest_suffix));
            self.read_manifest(&manifest_path)
        } else {
            (ManifestRead::Missing, None)
        };
        let stated_whole = self.stated_whole(value.as_ref(), &id);
        let foreign = self.foreign(value.as_ref());
        let foreign_check = self.check_foreign(&path, foreign.as_ref());
        Ok(AdoptedEntry {
            source: group.source.to_owned(),
            group: group.group.to_owned(),
            file: name.to_owned(),
            id,
            size,
            manifest,
            stated_whole,
            foreign,
            foreign_check,
        })
    }

    /// Reads and parses a manifest, refusing one longer than the bound.
    fn read_manifest(&self, path: &PathBuf) -> (ManifestRead, Option<Value>) {
        let Ok(file) = File::open(path) else {
            return (ManifestRead::Unreadable, None);
        };
        let bound = self.config.manifest_bytes_max;
        let mut bytes = Vec::new();
        if file
            .take(bound.saturating_add(1))
            .read_to_end(&mut bytes)
            .is_err()
        {
            return (ManifestRead::Unreadable, None);
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > bound {
            return (ManifestRead::TooLarge, None);
        }
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(value) => (ManifestRead::Read, Some(value)),
            Err(_error) => (ManifestRead::NotJson, None),
        }
    }

    fn stated_whole(&self, value: Option<&Value>, id: &ObjectId) -> DigestCheck {
        let stated = self.text_at(value, self.config.whole_digest_pointer.as_deref());
        match stated {
            None => DigestCheck::NotStated,
            Some(text) if ObjectId::from_hex(text) == Some(*id) => DigestCheck::Matches,
            Some(_other) => DigestCheck::Differs,
        }
    }

    fn foreign(&self, value: Option<&Value>) -> Option<ForeignDigest> {
        let stated = self.text_at(value, self.config.foreign_digest_pointer.as_deref())?;
        Some(ForeignDigest {
            method: self.config.foreign_digest_method.clone(),
            value: stated.to_owned(),
        })
    }

    fn text_at<'v>(&self, value: Option<&'v Value>, pointer: Option<&str>) -> Option<&'v str> {
        value?.pointer(pointer?)?.as_str()
    }

    /// Checks the sender's hash when a checker for its method was given.
    fn check_foreign(&self, path: &PathBuf, foreign: Option<&ForeignDigest>) -> ForeignCheck {
        let (Some(checker), Some(digest)) = (self.checker, foreign) else {
            return ForeignCheck::NotChecked;
        };
        if checker.method() != digest.method {
            return ForeignCheck::NotChecked;
        }
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) => return ForeignCheck::Failed(error.to_string()),
        };
        match checker.check(&mut file, &digest.value) {
            Ok(true) => ForeignCheck::Matches,
            Ok(false) => ForeignCheck::Differs,
            Err(reason) => ForeignCheck::Failed(reason),
        }
    }
}
