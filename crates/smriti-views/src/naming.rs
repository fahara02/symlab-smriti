//! Where each object lies in a view: a naming rule over the original names or over labels,
//! made safe (no empty, `.` or `..` part, no absolute path, no control character), and made
//! unique in the tree. Every choice depends only on the object's id and its names, so the same
//! archive gives the same tree.

use std::collections::BTreeSet;

use smriti_core::ObjectId;
use smriti_store::to_hex;

/// The folder of objects whose name could not be used.
pub const UNNAMED_FOLDER: &str = "_unnamed";
/// The folder part for an object without the label a rule asks for.
pub const UNLABELLED: &str = "_unlabelled";
/// The longest part of a path, in bytes.
const PART_BYTES_MAX: usize = 255;
/// The most parts of a path.
const PARTS_MAX: usize = 32;
/// Hex digits of the id added to a name that is taken already.
const SUFFIX_HEX: usize = 12;

/// How objects are named in a view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamingRule {
    /// The first name people gave the object (its path in the tree it came from), else its
    /// origin and id.
    OriginalNames,
    /// Folders by the values of these label keys, in order; the file keeps the last part of
    /// its original name.
    Labels {
        /// The label keys, one folder level each.
        keys: Vec<String>,
    },
    /// `<first two hex digits>/<id in hex>`.
    ObjectIds,
}

/// Labels of objects, as `(key, value)` pairs, given by the host (for example from the
/// attributes the archive keeps).
pub trait LabelSource {
    /// The labels of `object`.
    fn labels(&self, object: ObjectId) -> Vec<(String, String)>;
}

/// How a path was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    /// By the rule.
    AsRuled,
    /// By the rule, with the id added because the name was taken.
    Suffixed,
    /// The rule gave no usable name: under [`UNNAMED_FOLDER`].
    Unnamed,
}

/// The paths given so far in one tree.
#[derive(Debug, Default)]
pub struct Names {
    files: BTreeSet<String>,
    folders: BTreeSet<String>,
}

impl Names {
    /// The path of `object`, whose rule gave `wanted`, unique in the tree.
    pub fn place(&mut self, object: ObjectId, wanted: Option<String>) -> (String, Naming) {
        let hex = to_hex(&object.0);
        let by_rule = wanted.filter(|path| is_safe(path));
        if let Some(path) = by_rule {
            if self.free(&path) {
                return (self.take(path), Naming::AsRuled);
            }
            let suffix = hex.get(..SUFFIX_HEX).unwrap_or_default();
            let suffixed = format!("{path}~{suffix}");
            if is_safe(&suffixed) && self.free(&suffixed) {
                return (self.take(suffixed), Naming::Suffixed);
            }
        }
        (
            self.take(format!("{UNNAMED_FOLDER}/{hex}")),
            Naming::Unnamed,
        )
    }

    /// True when `path` is neither a file nor a folder of the tree, and no folder of it is a
    /// file.
    fn free(&self, path: &str) -> bool {
        !self.files.contains(path)
            && !self.folders.contains(path)
            && folders_of(path).all(|folder| !self.files.contains(folder))
    }

    fn take(&mut self, path: String) -> String {
        for folder in folders_of(&path) {
            let _new = self.folders.insert(folder.to_owned());
        }
        let _new = self.files.insert(path.clone());
        path
    }
}

/// Every folder of `path`: `a`, `a/b` for `a/b/c`.
fn folders_of(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/')
        .filter_map(move |(at, _)| path.get(..at))
}

/// True when `path` is relative, with at most 32 parts, each a plain name.
pub fn is_safe(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    !parts.is_empty() && parts.len() <= PARTS_MAX && parts.iter().all(|part| part_is_safe(part))
}

fn part_is_safe(part: &str) -> bool {
    !part.is_empty()
        && part != "."
        && part != ".."
        && part.len() <= PART_BYTES_MAX
        && !part
            .chars()
            .any(|character| character.is_control() || character == '\\')
}

/// The path a rule wants for an object with these names; none when it has none to give.
pub fn wanted_path(
    rule: &NamingRule,
    object: ObjectId,
    (names, origin): (&[String], &str),
    labels: Option<&dyn LabelSource>,
) -> Option<String> {
    let hex = to_hex(&object.0);
    match rule {
        NamingRule::OriginalNames => names
            .first()
            .cloned()
            .or_else(|| (!origin.is_empty()).then(|| format!("{origin}/{hex}"))),
        NamingRule::ObjectIds => Some(format!("{}/{hex}", hex.get(..2).unwrap_or_default())),
        NamingRule::Labels { keys } => {
            let found = labels
                .map(|source| source.labels(object))
                .unwrap_or_default();
            let mut parts: Vec<String> = keys.iter().map(|key| label_part(&found, key)).collect();
            let file = names
                .first()
                .and_then(|name| name.rsplit('/').next())
                .filter(|part| part_is_safe(part))
                .map_or(hex, str::to_owned);
            parts.push(file);
            Some(parts.join("/"))
        }
    }
}

/// The folder part for `key`: its first value, if it is a plain name.
fn label_part(found: &[(String, String)], key: &str) -> String {
    found
        .iter()
        .find(|(each, value)| each == key && part_is_safe(value) && !value.contains('/'))
        .map_or_else(|| UNLABELLED.to_owned(), |(_, value)| value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-VIEW-007
    #[test]
    fn unsafe_and_taken_names_are_made_safe_and_unique() {
        let one = ObjectId([1; 32]);
        let two = ObjectId([2; 32]);
        let mut names = Names::default();
        let (path, how) = names.place(one, Some("lot/a".to_owned()));
        assert_eq!((path.as_str(), how), ("lot/a", Naming::AsRuled));
        let (path, how) = names.place(two, Some("lot/a".to_owned()));
        assert_eq!(how, Naming::Suffixed);
        assert!(path.starts_with("lot/a~0202"));
        let (_path, how) = names.place(two, Some("lot/a/b".to_owned()));
        assert_eq!(how, Naming::Unnamed, "a file cannot be a folder");
        for bad in ["../up", "/root", "a//b", "a/./b", "a\\b", ""] {
            let (path, how) = names.place(one, Some(bad.to_owned()));
            assert_eq!(how, Naming::Unnamed, "{bad}");
            assert!(path.starts_with(UNNAMED_FOLDER));
        }
    }
}
