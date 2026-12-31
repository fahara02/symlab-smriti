//! The name of the folder, at a volume's root, that holds its label and manifest: a setting,
//! checked, so no key can ever take it.

use std::fmt;

use crate::folder::BOOKKEEPING_FOLDER;

/// The longest folder name, in bytes.
const NAME_BYTES_MAX: usize = 64;

/// The folder at a volume's root that holds its label and manifest. It starts with a dot, which
/// no key may, so it never meets a copy.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct VolumeFolder(String);

/// Why a text is not a volume folder name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FolderNameProblem {
    /// It does not start with a dot.
    NoLeadingDot,
    /// It is empty after the dot, or longer than 64 bytes.
    Length,
    /// A character other than ASCII letters, digits, `-` and `_` follows the dot.
    Character(char),
}

impl VolumeFolder {
    /// Checks `name`: a dot, then 1 to 63 ASCII letters, digits, `-` or `_`.
    pub fn new(name: &str) -> Result<VolumeFolder, FolderNameProblem> {
        let rest = name
            .strip_prefix('.')
            .ok_or(FolderNameProblem::NoLeadingDot)?;
        if rest.is_empty() || name.len() > NAME_BYTES_MAX {
            return Err(FolderNameProblem::Length);
        }
        let wrong = rest.chars().find(|character| {
            !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
        });
        match wrong {
            Some(character) => Err(FolderNameProblem::Character(character)),
            None => Ok(VolumeFolder(name.to_owned())),
        }
    }

    /// The name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True for the place's own bookkeeping folder, `.smriti`.
    pub fn is_default(&self) -> bool {
        self.0 == BOOKKEEPING_FOLDER
    }
}

impl Default for VolumeFolder {
    /// The place's own bookkeeping folder, `.smriti`.
    fn default() -> Self {
        VolumeFolder(BOOKKEEPING_FOLDER.to_owned())
    }
}

impl fmt::Display for VolumeFolder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-VOLUME-011
    #[test]
    fn a_folder_name_is_checked() {
        assert!(VolumeFolder::new(".volume").is_ok());
        assert!(VolumeFolder::default().is_default());
        assert_eq!(
            VolumeFolder::new("volume"),
            Err(FolderNameProblem::NoLeadingDot)
        );
        assert_eq!(VolumeFolder::new("."), Err(FolderNameProblem::Length));
        assert_eq!(
            VolumeFolder::new(".a/b"),
            Err(FolderNameProblem::Character('/'))
        );
        assert_eq!(
            VolumeFolder::new(&format!(".{}", "a".repeat(64))),
            Err(FolderNameProblem::Length)
        );
    }
}
