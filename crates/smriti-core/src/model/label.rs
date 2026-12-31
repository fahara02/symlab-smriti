//! Labels: opaque key and value strings a person or a sender attaches to an object, such as
//! `collection=north` or `year=2024`. Smriti never reads meaning into them; it keeps them,
//! bounded and checked, journals every change, and lets queries group by them.
//!
//! A change sets some keys and unsets others. Its keys are strictly increasing within each list
//! and appear in only one of them. The fold that applies a change to an object's labels skips a
//! change that would leave more than `LABELS_MAX` labels, so the fold stays total and bounded
//! even though the core cannot see an object's labels when it records the change.

use crate::base::ids::ObjectId;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::defaults::{LABEL_KEY_BYTES_MAX, LABEL_VALUE_BYTES_MAX, LABELS_MAX};

/// One label: an opaque key and value.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Label {
    /// The key: 1 to `LABEL_KEY_BYTES_MAX` bytes of `a-z`, `0-9`, `.`, `_` and `-`, starting
    /// with a letter or a digit.
    pub key: String,
    /// The value: 1 to `LABEL_VALUE_BYTES_MAX` bytes of text with no control character.
    pub value: String,
}

/// A change of an object's labels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelChange {
    /// The object.
    pub object: ObjectId,
    /// Labels to set, replacing a label of the same key; keys strictly increasing.
    pub set: Vec<Label>,
    /// Keys to unset; strictly increasing.
    pub unset: Vec<String>,
}

/// Why labels are refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LabelProblem {
    /// A change that sets and unsets nothing.
    Empty,
    /// More than `LABELS_MAX` labels, in a change or on an object after it.
    TooMany,
    /// A key that is empty or longer than `LABEL_KEY_BYTES_MAX` bytes.
    KeyLength,
    /// A key with a character outside `a-z`, `0-9`, `.`, `_`, `-`, or not starting with a
    /// letter or a digit.
    KeyCharacters,
    /// A value that is empty or longer than `LABEL_VALUE_BYTES_MAX` bytes.
    ValueLength,
    /// A value with a control character.
    ValueCharacters,
    /// Keys not strictly increasing, or a key both set and unset.
    KeyOrder,
}

/// Checks one key.
///
/// # Errors
/// The problem found.
pub fn check_key(key: &str) -> Result<(), LabelProblem> {
    if key.is_empty() || !within(key.len(), LABEL_KEY_BYTES_MAX) {
        return Err(LabelProblem::KeyLength);
    }
    let allowed = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    };
    let first_ok = key
        .bytes()
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if first_ok && key.bytes().all(allowed) {
        Ok(())
    } else {
        Err(LabelProblem::KeyCharacters)
    }
}

/// Checks one label.
///
/// # Errors
/// The problem found.
pub fn check_label(label: &Label) -> Result<(), LabelProblem> {
    check_key(&label.key)?;
    if label.value.is_empty() || !within(label.value.len(), LABEL_VALUE_BYTES_MAX) {
        return Err(LabelProblem::ValueLength);
    }
    if label.value.chars().any(char::is_control) {
        return Err(LabelProblem::ValueCharacters);
    }
    Ok(())
}

/// Checks a change on its own: every label and key, the order, and the bound.
///
/// # Errors
/// The first problem found.
pub fn check_change(set: &[Label], unset: &[String]) -> Result<(), LabelProblem> {
    if set.is_empty() && unset.is_empty() {
        return Err(LabelProblem::Empty);
    }
    if !within(set.len(), LABELS_MAX) || !within(unset.len(), LABELS_MAX) {
        return Err(LabelProblem::TooMany);
    }
    set.iter().try_for_each(check_label)?;
    unset.iter().try_for_each(|key| check_key(key))?;
    let keys_set = set.iter().map(|label| label.key.as_str());
    let both = set.iter().any(|label| unset.contains(&label.key));
    if !increasing(keys_set) || !increasing(unset.iter().map(String::as_str)) || both {
        return Err(LabelProblem::KeyOrder);
    }
    Ok(())
}

/// The labels after `change`, or why the fold skips it: the change is not valid, or the object
/// would hold more than `LABELS_MAX` labels. `labels` is sorted by key, each key once.
///
/// # Errors
/// The problem; the labels are then unchanged.
pub fn changed_labels(labels: &[Label], change: &LabelChange) -> Result<Vec<Label>, LabelProblem> {
    check_change(&change.set, &change.unset)?;
    let mut next: Vec<Label> = labels
        .iter()
        .filter(|label| !change.unset.contains(&label.key))
        .filter(|label| !change.set.iter().any(|set| set.key == label.key))
        .cloned()
        .collect();
    next.extend(change.set.iter().cloned());
    next.sort_unstable();
    if within(next.len(), LABELS_MAX) {
        Ok(next)
    } else {
        Err(LabelProblem::TooMany)
    }
}

/// The value of `key` among `labels`.
#[must_use]
pub fn label_value<'a>(labels: &'a [Label], key: &str) -> Option<&'a str> {
    labels
        .iter()
        .find(|label| label.key == key)
        .map(|label| label.value.as_str())
}

/// True when `length` is at most `limit`.
fn within(length: usize, limit: u64) -> bool {
    u64::try_from(length).is_ok_and(|length| length <= limit)
}

/// True when the keys are strictly increasing.
fn increasing<'a>(keys: impl Iterator<Item = &'a str>) -> bool {
    let mut before: Option<&str> = None;
    for key in keys {
        if before.is_some_and(|before| before >= key) {
            return false;
        }
        before = Some(key);
    }
    true
}

impl Encode for Label {
    fn encode(&self, out: &mut Encoder) {
        out.text(&self.key);
        out.text(&self.value);
    }
}

impl Decode for Label {
    fn decode(input: &mut Decoder<'_>) -> Result<Label, DecodeError> {
        let at = input.position();
        let label = Label {
            key: input.text()?,
            value: input.text()?,
        };
        check_label(&label).map_err(|_| DecodeError::BadText { at })?;
        Ok(label)
    }
}

impl Encode for LabelChange {
    fn encode(&self, out: &mut Encoder) {
        self.object.encode(out);
        out.list(&self.set);
        out.list(&self.unset);
    }
}

impl Decode for LabelChange {
    fn decode(input: &mut Decoder<'_>) -> Result<LabelChange, DecodeError> {
        let object = ObjectId::decode(input)?;
        let at = input.position();
        let set: Vec<Label> = input.list()?;
        let unset: Vec<String> = input.list()?;
        check_change(&set, &unset).map_err(|_| DecodeError::NotCanonical { at })?;
        Ok(LabelChange { object, set, unset })
    }
}
