//! The adopted layout: an existing tree `<root>/<source>/<group>/<file>`, each file with a JSON
//! manifest beside it named by a configured suffix. The adapter reads it in place and never
//! moves, renames or writes anything in it. Identity is the SHA-256 of the whole file, computed
//! here; the sender's own hash is kept as a named foreign digest and checked only by a checker
//! that knows its method.

mod entry;
pub mod listing;
mod walk;

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;

use crate::error::LayoutError;
use crate::object_id::{ForeignDigest, ObjectId};

/// How an adopted tree is read. Everything that differs between trees is here, not in code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdoptConfig {
    /// The suffix that turns a file name into its manifest's name, e.g. `.manifest.json`.
    pub manifest_suffix: String,
    /// JSON pointer (RFC 6901) to the sender's own hash in the manifest, if it has one.
    pub foreign_digest_pointer: Option<String>,
    /// The name the sender's hash is kept under: its method.
    pub foreign_digest_method: String,
    /// JSON pointer to a whole-file SHA-256 stated by the manifest, compared with the computed
    /// identity when present.
    pub whole_digest_pointer: Option<String>,
    /// Top-level folders that are not data (pick-up places, journals, status, programs).
    pub skipped_folders: Vec<String>,
    /// Most entries in one folder: bounds memory to one group's names. Default 64,000.
    pub entries_per_folder_max: u32,
    /// Longest manifest read, in bytes. Default 65,536.
    pub manifest_bytes_max: u64,
    /// Bytes read at a time while hashing. Default 65,536.
    pub buffer_bytes: u32,
}

impl AdoptConfig {
    /// A configuration with the given manifest suffix and foreign method name, the four usual
    /// non-data folders skipped (`_incoming`, `_journal`, `_status`, `_bin`), and default bounds.
    pub fn new(manifest_suffix: &str, foreign_digest_method: &str) -> AdoptConfig {
        AdoptConfig {
            manifest_suffix: manifest_suffix.to_owned(),
            foreign_digest_pointer: None,
            foreign_digest_method: foreign_digest_method.to_owned(),
            whole_digest_pointer: None,
            skipped_folders: ["_incoming", "_journal", "_status", "_bin"]
                .map(str::to_owned)
                .to_vec(),
            entries_per_folder_max: 64_000,
            manifest_bytes_max: 65_536,
            buffer_bytes: 65_536,
        }
    }
}

/// Checks a sender's hash by the sender's own method.
pub trait ForeignDigestChecker {
    /// The method this checker knows; it is used only for digests kept under this name.
    fn method(&self) -> &str;
    /// Whether the file's bytes give `stated` by the method. `Err` when the check could not run.
    fn check(&self, file: &mut dyn Read, stated: &str) -> Result<bool, String>;
}

/// One file of the tree, as adopted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdoptedEntry {
    /// The source folder.
    pub source: String,
    /// The group folder.
    pub group: String,
    /// The file's name.
    pub file: String,
    /// SHA-256 of the whole file, computed by the adapter.
    pub id: ObjectId,
    /// Size in bytes.
    pub size: u64,
    /// How its manifest was read.
    pub manifest: ManifestRead,
    /// The manifest's stated whole-file hash against the computed one.
    pub stated_whole: DigestCheck,
    /// The sender's own hash, kept under the configured method name.
    pub foreign: Option<ForeignDigest>,
    /// The result of checking the sender's hash.
    pub foreign_check: ForeignCheck,
}

/// How a manifest was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestRead {
    /// Read and parsed.
    Read,
    /// No manifest beside the file.
    Missing,
    /// Longer than the configured bound.
    TooLarge,
    /// Not JSON.
    NotJson,
    /// It could not be read.
    Unreadable,
}

/// A stated hash against the computed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigestCheck {
    /// The manifest states none (or there is no manifest, or no pointer is configured).
    NotStated,
    /// They are equal.
    Matches,
    /// They differ: a mismatch for a person, never a silent replacement.
    Differs,
}

/// The result of checking a sender's own hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForeignCheck {
    /// No checker for this method was given, or there is no foreign digest.
    NotChecked,
    /// The checker agrees.
    Matches,
    /// The checker disagrees.
    Differs,
    /// The checker could not run; its reason.
    Failed(String),
}

/// Why something in the tree is not an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SkipReason {
    /// A configured non-data folder; not entered.
    NotData,
    /// A file outside any group (at the root or directly in a source).
    NotInAGroup,
    /// A folder inside a group; not entered.
    FolderInGroup,
    /// A symbolic link; never followed.
    Link,
    /// Not a regular file or folder.
    Special,
    /// A name that is not UTF-8.
    NameNotUtf8,
    /// A data file that could not be read; nothing is known of it.
    Unreadable,
}

/// What the walk found, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// A data file and what its manifest says.
    Object(AdoptedEntry),
    /// A manifest without its file.
    OrphanManifest {
        /// Path below the root, `/`-separated.
        path: String,
    },
    /// Something that is not an object.
    Skipped {
        /// Path below the root, `/`-separated (non-UTF-8 bytes replaced).
        path: String,
        /// Why.
        reason: SkipReason,
    },
}

/// Counts of a walk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdoptSummary {
    /// Data files adopted.
    pub objects: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Manifests without a file.
    pub orphans: u64,
    /// Entries skipped.
    pub skipped: u64,
    /// Whether the visitor stopped the walk early.
    pub stopped: bool,
}

/// Walks the tree at `root` in byte order of names, one group at a time, calling `visit` for
/// everything found. Memory holds at most one folder's names per level (root, source, group).
pub fn adopt(
    root: &Path,
    config: &AdoptConfig,
    checker: Option<&dyn ForeignDigestChecker>,
    visit: &mut dyn FnMut(Found) -> ControlFlow<()>,
) -> Result<AdoptSummary, LayoutError> {
    walk::walk(root, config, checker, visit)
}
