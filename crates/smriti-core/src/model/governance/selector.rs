//! Label selectors: which objects a rule or a hold is about. An object carries labels, key to
//! value (the labels themselves belong to the attributes module; this module only reads them
//! through `Labels`). A selector is an AND of terms, each `key = value` or `key exists`; a
//! selector with no terms matches every object.
//!
//! This is the one shared definition of a selector for placement rules and holds. It is kept
//! small on purpose, to merge onto the attributes work: there an object's labels are a list of
//! `Label { key, value }` read with `label_value`; `Labels` here is that list keyed by `key`, and
//! `LabelTerm::holds` asks for one key's value exactly as `label_value` does. On the merge,
//! `LabelLookup` is answered from the attributes' labels; nothing else here changes.

use std::collections::BTreeMap;

use crate::base::ids::ObjectId;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};

/// An object's labels, key to value, sorted by key.
pub type Labels = BTreeMap<String, String>;

/// Where the labels of an object come from: the attributes of the archive, or a test.
pub trait LabelLookup {
    /// The labels of `object`; empty when it has none.
    fn labels(&self, object: ObjectId) -> Labels;
}

/// No labels for any object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NoLabels;

impl LabelLookup for NoLabels {
    fn labels(&self, _object: ObjectId) -> Labels {
        Labels::new()
    }
}

impl LabelLookup for BTreeMap<ObjectId, Labels> {
    fn labels(&self, object: ObjectId) -> Labels {
        self.get(&object).cloned().unwrap_or_default()
    }
}

/// Bytes of a label key or value at most, in a selector.
pub const LABEL_BYTES_MAX: usize = 128;
/// Terms of one selector at most.
pub const SELECTOR_TERMS_MAX: usize = 16;

/// One term of a selector.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LabelTerm {
    /// The label `key` has exactly `value`.
    Equals {
        /// The key.
        key: String,
        /// The value.
        value: String,
    },
    /// The label `key` is there, with any value.
    Exists {
        /// The key.
        key: String,
    },
}

/// An AND of terms. No terms: every object.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LabelSelector {
    /// The terms, all of which must hold.
    pub terms: Vec<LabelTerm>,
}

/// Why a selector was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SelectorProblem {
    /// More terms than `SELECTOR_TERMS_MAX`.
    TooManyTerms,
    /// A key that is empty.
    EmptyKey,
    /// A key or value longer than `LABEL_BYTES_MAX`.
    TooLong,
}

impl LabelTerm {
    /// True when `labels` satisfy the term.
    #[must_use]
    pub fn holds(&self, labels: &Labels) -> bool {
        match self {
            LabelTerm::Equals { key, value } => labels.get(key) == Some(value),
            LabelTerm::Exists { key } => labels.contains_key(key),
        }
    }

    /// The key and value, for checks.
    fn parts(&self) -> (&str, &str) {
        match self {
            LabelTerm::Equals { key, value } => (key, value),
            LabelTerm::Exists { key } => (key, ""),
        }
    }
}

impl LabelSelector {
    /// The selector of every object.
    #[must_use]
    pub const fn every() -> LabelSelector {
        LabelSelector { terms: Vec::new() }
    }

    /// True when every term holds for `labels`.
    #[must_use]
    pub fn matches(&self, labels: &Labels) -> bool {
        self.terms.iter().all(|term| term.holds(labels))
    }

    /// Checks the selector's limits.
    ///
    /// # Errors
    /// The first problem found.
    pub fn check(&self) -> Result<(), SelectorProblem> {
        if self.terms.len() > SELECTOR_TERMS_MAX {
            return Err(SelectorProblem::TooManyTerms);
        }
        for term in &self.terms {
            let (key, value) = term.parts();
            if key.is_empty() {
                return Err(SelectorProblem::EmptyKey);
            }
            if key.len() > LABEL_BYTES_MAX || value.len() > LABEL_BYTES_MAX {
                return Err(SelectorProblem::TooLong);
            }
        }
        Ok(())
    }
}

impl Encode for LabelTerm {
    fn encode(&self, out: &mut Encoder) {
        match self {
            LabelTerm::Equals { key, value } => {
                out.tag(0);
                out.text(key);
                out.text(value);
            }
            LabelTerm::Exists { key } => {
                out.tag(1);
                out.text(key);
            }
        }
    }
}

impl Decode for LabelTerm {
    fn decode(input: &mut Decoder<'_>) -> Result<LabelTerm, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(LabelTerm::Equals {
                key: input.text()?,
                value: input.text()?,
            }),
            1 => Ok(LabelTerm::Exists { key: input.text()? }),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

impl Encode for LabelSelector {
    fn encode(&self, out: &mut Encoder) {
        out.list(&self.terms);
    }
}

impl Decode for LabelSelector {
    fn decode(input: &mut Decoder<'_>) -> Result<LabelSelector, DecodeError> {
        let at = input.position();
        let selector = LabelSelector {
            terms: input.list()?,
        };
        selector
            .check()
            .map_err(|_| DecodeError::BadNumber { at })?;
        Ok(selector)
    }
}
