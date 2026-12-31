//! Corrections: a person says that object `by` supersedes object `retired`. The link is kept
//! both ways (the retired object's record names its successor, the successor's record names
//! what it supersedes). The retired object is only hidden from views: its copies stay, are
//! checked and repaired as before, and nothing of it is removed by the correction (guarantee 3).
//! Who decided and why are in the journal record, with the record's moment.

use crate::base::ids::ObjectId;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};

/// The longest name of the person who decided, in bytes.
pub const CORRECTION_WHO_BYTES_MAX: u64 = 128;
/// The longest reason, in bytes.
pub const CORRECTION_WHY_BYTES_MAX: u64 = 1_024;
/// The most objects one object may supersede, so its record stays small.
pub const SUPERSEDES_MAX: u64 = 256;

/// One correction: `by` supersedes `retired`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Correction {
    /// The object retired: hidden from views, kept.
    pub retired: ObjectId,
    /// The object that supersedes it.
    pub by: ObjectId,
    /// Who decided, in their own words.
    pub who: String,
    /// Why.
    pub why: String,
}

/// Why a correction does not fit its own limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CorrectionProblem {
    /// An object cannot supersede itself.
    SameObject,
    /// Nobody is named.
    NoWho,
    /// The name is longer than [`CORRECTION_WHO_BYTES_MAX`] or holds a line break.
    WhoTooLong,
    /// No reason is given.
    NoWhy,
    /// The reason is longer than [`CORRECTION_WHY_BYTES_MAX`].
    WhyTooLong,
}

impl Correction {
    /// Checks the correction's own limits.
    ///
    /// # Errors
    /// The first problem found, in the order of [`CorrectionProblem`].
    pub fn check(&self) -> Result<(), CorrectionProblem> {
        if self.retired == self.by {
            return Err(CorrectionProblem::SameObject);
        }
        if self.who.is_empty() {
            return Err(CorrectionProblem::NoWho);
        }
        if !within(self.who.len(), CORRECTION_WHO_BYTES_MAX) || self.who.contains('\n') {
            return Err(CorrectionProblem::WhoTooLong);
        }
        if self.why.is_empty() {
            return Err(CorrectionProblem::NoWhy);
        }
        if !within(self.why.len(), CORRECTION_WHY_BYTES_MAX) {
            return Err(CorrectionProblem::WhyTooLong);
        }
        Ok(())
    }
}

/// True when `length` is at most `limit`.
fn within(length: usize, limit: u64) -> bool {
    u64::try_from(length).is_ok_and(|length| length <= limit)
}

impl Encode for Correction {
    fn encode(&self, out: &mut Encoder) {
        self.retired.encode(out);
        self.by.encode(out);
        out.text(&self.who);
        out.text(&self.why);
    }
}

impl Decode for Correction {
    fn decode(input: &mut Decoder<'_>) -> Result<Correction, DecodeError> {
        let at = input.position();
        let correction = Correction {
            retired: ObjectId::decode(input)?,
            by: ObjectId::decode(input)?,
            who: input.text()?,
            why: input.text()?,
        };
        correction
            .check()
            .map_err(|_problem| DecodeError::BadNumber { at })?;
        Ok(correction)
    }
}
