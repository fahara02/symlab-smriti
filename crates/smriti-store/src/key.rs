//! Keys: the names of files at a place, checked so that no key can leave the place, hide a file
//! or reach the place's own bookkeeping.

use std::fmt;

/// Longest key, in bytes.
pub const KEY_BYTES_MAX: usize = 1024;
/// Longest component of a key, in bytes: the common file-name limit of Linux file systems.
pub const COMPONENT_BYTES_MAX: usize = 255;
/// Most components in one key. It bounds the depth of every listing walk.
pub const COMPONENTS_MAX: usize = 16;

/// The name of one file at a place: components joined by `/`, each made of ASCII letters,
/// digits and `. _ - = +`, never starting with a dot.
///
/// ```
/// use smriti_store::Key;
/// assert!(Key::new("3c0/ff4/0=smriti_object_1").is_ok());
/// assert!(Key::new("../escape").is_err());
/// ```
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(String);

/// A folder of keys: zero or more components, with the same rules as a key.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Prefix(String);

/// Why a text is not a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyProblem {
    /// The text is empty.
    Empty,
    /// The text is longer than [`KEY_BYTES_MAX`].
    TooLong,
    /// More components than [`COMPONENTS_MAX`].
    TooDeep,
    /// Two slashes in a row, or a slash at either end.
    EmptyComponent,
    /// A component longer than [`COMPONENT_BYTES_MAX`].
    ComponentTooLong,
    /// A component starts with a dot: `.`, `..` and hidden names are refused.
    LeadingDot,
    /// A character outside the allowed set.
    Character(char),
}

impl Key {
    /// Checks `text` and makes a key of it.
    pub fn new(text: &str) -> Result<Key, KeyProblem> {
        if text.is_empty() {
            return Err(KeyProblem::Empty);
        }
        check_components(text)?;
        Ok(Key(text.to_owned()))
    }

    /// The key as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The components of the key, in order.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }
}

impl Prefix {
    /// The whole place.
    pub fn root() -> Prefix {
        Prefix(String::new())
    }

    /// Checks `text` (empty means the whole place) and makes a prefix of it.
    pub fn new(text: &str) -> Result<Prefix, KeyProblem> {
        if !text.is_empty() {
            check_components(text)?;
        }
        Ok(Prefix(text.to_owned()))
    }

    /// The prefix as text, empty for the whole place.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The components of the prefix, in order; none for the whole place.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.0.split('/').filter(|part| !part.is_empty())
    }
}

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Checks every component of a non-empty text.
fn check_components(text: &str) -> Result<(), KeyProblem> {
    if text.len() > KEY_BYTES_MAX {
        return Err(KeyProblem::TooLong);
    }
    let mut count: usize = 0;
    for component in text.split('/') {
        count = count.saturating_add(1);
        if count > COMPONENTS_MAX {
            return Err(KeyProblem::TooDeep);
        }
        check_component(component)?;
    }
    Ok(())
}

/// Checks one component.
pub(crate) fn check_component(component: &str) -> Result<(), KeyProblem> {
    if component.is_empty() {
        return Err(KeyProblem::EmptyComponent);
    }
    if component.len() > COMPONENT_BYTES_MAX {
        return Err(KeyProblem::ComponentTooLong);
    }
    if component.starts_with('.') {
        return Err(KeyProblem::LeadingDot);
    }
    match component.chars().find(|character| !allowed(*character)) {
        Some(character) => Err(KeyProblem::Character(character)),
        None => Ok(()),
    }
}

/// The characters a component may hold: portable across Linux, Windows and object stores.
fn allowed(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '=' | '+')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_keys_pass() {
        assert!(Key::new("a").is_ok());
        assert!(Key::new("3c0/ff4/240/0=ocfl_1.1").is_ok());
        assert!(Prefix::new("").is_ok());
    }

    #[test]
    fn escapes_and_hidden_names_are_refused() {
        assert_eq!(Key::new(""), Err(KeyProblem::Empty));
        assert_eq!(Key::new("../a"), Err(KeyProblem::LeadingDot));
        assert_eq!(Key::new("a/./b"), Err(KeyProblem::LeadingDot));
        assert_eq!(Key::new(".smriti/place-id"), Err(KeyProblem::LeadingDot));
    }

    #[test]
    fn empty_parts_and_strange_characters_are_refused() {
        assert_eq!(Key::new("/a"), Err(KeyProblem::EmptyComponent));
        assert_eq!(Key::new("a//b"), Err(KeyProblem::EmptyComponent));
        assert_eq!(Key::new("a\\b"), Err(KeyProblem::Character('\\')));
        assert_eq!(Key::new("a:b"), Err(KeyProblem::Character(':')));
    }

    #[test]
    fn length_and_depth_are_bounded() {
        let deep = vec!["a"; COMPONENTS_MAX + 1].join("/");
        assert_eq!(Key::new(&deep), Err(KeyProblem::TooDeep));
        let long = "a".repeat(COMPONENT_BYTES_MAX + 1);
        assert_eq!(Key::new(&long), Err(KeyProblem::ComponentTooLong));
    }
}
