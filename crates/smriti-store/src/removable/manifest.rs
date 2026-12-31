//! The manifest of a removable volume: every file on it, with its size and SHA-256.
//!
//! On the volume it lives as a log, one line per change, appended and flushed after every write
//! or removal: `+ <size> <sha256> <key>` or `- <key>`. Folded, it is a [`Manifest`], whose own
//! bytes ([`Manifest::encode`]) list every file once, sorted by key: one byte form per manifest.
//! A last line cut short by a crash is not part of the log and is cut off before the next line.

use std::collections::BTreeMap;

use crate::ids::{Sha256Bytes, to_hex};
use crate::key::Key;

/// The first line of a manifest and of its log.
pub const MANIFEST_HEADER: &str = "smriti-volume-manifest 1";

/// One file on the volume as the manifest knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ManifestEntry {
    /// Its size in bytes.
    pub size: u64,
    /// The SHA-256 of its bytes when it was written.
    pub sha256: Sha256Bytes,
}

/// Every file on a volume, by key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    entries: BTreeMap<Key, ManifestEntry>,
}

/// Why a manifest could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestProblem {
    /// The first line is not [`MANIFEST_HEADER`].
    Header,
    /// A whole line (counted from 1, the header being line 1) is not a change.
    Line(u64),
    /// More files than the bound.
    TooLarge {
        /// The bound.
        entries_max: u64,
    },
}

/// A manifest read from its log, and where the whole lines end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadLog {
    /// The folded manifest.
    pub manifest: Manifest,
    /// The length of the log's whole lines in bytes; anything after was cut short.
    pub whole_bytes: u64,
}

impl Manifest {
    /// The entry of `key`.
    pub fn get(&self, key: &Key) -> Option<&ManifestEntry> {
        self.entries.get(key)
    }

    /// How many files.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when no file is listed.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every file, sorted by key.
    pub fn iter(&self) -> impl Iterator<Item = (&Key, &ManifestEntry)> {
        self.entries.iter()
    }

    /// Lists a file (replacing what was listed for its key).
    pub fn insert(&mut self, key: Key, entry: ManifestEntry) {
        let _earlier = self.entries.insert(key, entry);
    }

    /// Forgets a file; true when it was listed.
    pub fn remove(&mut self, key: &Key) -> bool {
        self.entries.remove(key).is_some()
    }

    /// The manifest's bytes: the header, then one `+` line per file, sorted by key.
    pub fn encode(&self) -> Vec<u8> {
        let mut text = format!("{MANIFEST_HEADER}\n");
        for (key, entry) in &self.entries {
            text.push_str(&added_line(key, entry));
        }
        text.into_bytes()
    }

    /// Folds a log (or a manifest's own bytes) of at most `entries_max` files.
    pub fn decode(bytes: &[u8], entries_max: u64) -> Result<ReadLog, ManifestProblem> {
        let whole = whole_lines(bytes);
        let text = std::str::from_utf8(whole).map_err(|_text| ManifestProblem::Header)?;
        let mut lines = text.split_terminator('\n');
        if lines.next() != Some(MANIFEST_HEADER) {
            return Err(ManifestProblem::Header);
        }
        let mut manifest = Manifest::default();
        let mut number: u64 = 1;
        for line in lines {
            number = number.saturating_add(1);
            manifest.apply(line).ok_or(ManifestProblem::Line(number))?;
            if u64::try_from(manifest.len()).unwrap_or(u64::MAX) > entries_max {
                return Err(ManifestProblem::TooLarge { entries_max });
            }
        }
        let whole_bytes = u64::try_from(whole.len()).unwrap_or(u64::MAX);
        Ok(ReadLog {
            manifest,
            whole_bytes,
        })
    }

    /// Applies one line of a log; none when it is not a change.
    fn apply(&mut self, line: &str) -> Option<()> {
        if let Some(key) = line.strip_prefix("- ") {
            let _listed = self.remove(&Key::new(key).ok()?);
            return Some(());
        }
        let mut parts = line.strip_prefix("+ ")?.splitn(3, ' ');
        let size_text = parts.next()?;
        if size_text.is_empty() || !size_text.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let size = size_text.parse().ok()?;
        let sha256 = digest_from_hex(parts.next()?)?;
        let key = Key::new(parts.next()?).ok()?;
        self.insert(key, ManifestEntry { size, sha256 });
        Some(())
    }
}

/// The log line that lists a file.
pub(crate) fn added_line(key: &Key, entry: &ManifestEntry) -> String {
    format!("+ {} {} {key}\n", entry.size, to_hex(&entry.sha256))
}

/// The log line that forgets a file.
pub(crate) fn removed_line(key: &Key) -> String {
    format!("- {key}\n")
}

/// The bytes up to and with the last line feed.
fn whole_lines(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .rposition(|byte| *byte == b'\n')
        .map_or(0, |position| position.saturating_add(1));
    bytes.get(..end).unwrap_or_default()
}

/// Reads 64 lowercase hexadecimal digits.
fn digest_from_hex(text: &str) -> Option<Sha256Bytes> {
    let digits = text.as_bytes();
    if digits.len() != 64 || digits.iter().any(u8::is_ascii_uppercase) {
        return None;
    }
    let mut digest = [0_u8; 32];
    for (slot, pair) in digest.iter_mut().zip(digits.as_chunks::<2>().0) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(size: u64, fill: u8) -> ManifestEntry {
        ManifestEntry {
            size,
            sha256: [fill; 32],
        }
    }

    fn key(text: &str) -> Key {
        Key::new(text).unwrap()
    }

    // covers: REQ-VOLUME-003
    #[test]
    fn a_log_folds_to_a_manifest_with_one_byte_form() {
        let mut log = format!("{MANIFEST_HEADER}\n");
        log.push_str(&added_line(&key("b/2"), &entry(2, 2)));
        log.push_str(&added_line(&key("a/1"), &entry(1, 1)));
        log.push_str(&added_line(&key("c"), &entry(3, 3)));
        log.push_str(&removed_line(&key("c")));
        let read = Manifest::decode(log.as_bytes(), 10).unwrap();
        assert_eq!(read.manifest.len(), 2);
        let mut by_hand = Manifest::default();
        by_hand.insert(key("a/1"), entry(1, 1));
        by_hand.insert(key("b/2"), entry(2, 2));
        assert_eq!(read.manifest.encode(), by_hand.encode());
        let again = Manifest::decode(&by_hand.encode(), 10).map(|read| read.manifest);
        assert_eq!(again, Ok(by_hand));
    }

    // covers: REQ-VOLUME-003
    #[test]
    fn a_line_cut_short_is_left_out_and_a_bad_line_is_refused() {
        let mut log = format!("{MANIFEST_HEADER}\n");
        log.push_str(&added_line(&key("a"), &entry(1, 1)));
        let whole = log.len();
        log.push_str("+ 12 ab");
        let read = Manifest::decode(log.as_bytes(), 10);
        assert_eq!(read.as_ref().map(|read| read.manifest.len()), Ok(1));
        assert_eq!(
            read.map(|read| read.whole_bytes),
            Ok(u64::try_from(whole).unwrap())
        );
        let bad = format!("{MANIFEST_HEADER}\n+ x y z\n");
        assert_eq!(
            Manifest::decode(bad.as_bytes(), 10),
            Err(ManifestProblem::Line(2))
        );
        assert_eq!(
            Manifest::decode(b"other\n", 10),
            Err(ManifestProblem::Header)
        );
    }
}
