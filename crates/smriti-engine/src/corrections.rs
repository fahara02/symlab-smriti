//! Corrections through the engine: the index is asked first, so a correction names two
//! accepted objects, retires only a current one, and never builds a cycle. The core records it;
//! the retired object's copies stay, are checked and repaired as before, and are never removed
//! by the correction.

use smriti_core::{Answer, Command, Correction, ObjectId, ObjectRecord, SUPERSEDES_MAX};

use crate::engine::Engine;
use crate::error::EngineError;

/// Why the engine refuses a correction before the core sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CorrectionRefusal {
    /// The object to retire was never accepted.
    UnknownRetired(ObjectId),
    /// The successor was never accepted.
    UnknownSuccessor(ObjectId),
    /// The object to retire is retired already.
    AlreadyRetired {
        /// The object.
        retired: ObjectId,
        /// Its successor.
        by: ObjectId,
    },
    /// The successor is itself retired: correct to its successor instead.
    SuccessorRetired {
        /// The successor named.
        successor: ObjectId,
        /// Its own successor.
        by: ObjectId,
    },
    /// The successor supersedes as many objects as one record may name.
    SuccessorFull(ObjectId),
    /// A revocation names a correction that does not stand: the object is not retired by
    /// that successor.
    NotStanding {
        /// The object named as retired.
        retired: ObjectId,
        /// The successor named.
        by: ObjectId,
    },
}

impl Engine {
    /// Records that `correction.by` supersedes `correction.retired`, then runs. The answer is
    /// the core's: `Taken`, or a refusal for a correction that does not fit its own limits.
    ///
    /// # Errors
    /// [`EngineError::Correction`] when the index does not allow it; any error of a step.
    pub fn correct(&mut self, correction: Correction) -> Result<Answer, EngineError> {
        self.allow_correction(&correction)?;
        let answer = self.core.step(&Command::Correct(correction))?;
        self.run_until_idle()?;
        Ok(answer)
    }

    /// Revokes the correction that stands for `correction.retired` (its successor named in
    /// `correction.by`), then runs: the retired object is current again, and may be corrected
    /// anew.
    ///
    /// # Errors
    /// [`EngineError::Correction`] when that correction does not stand; any error of a step.
    pub fn revoke_correction(&mut self, correction: Correction) -> Result<Answer, EngineError> {
        let standing = self
            .record(correction.retired)?
            .is_some_and(|record| record.superseded_by == Some(correction.by));
        if !standing {
            return Err(EngineError::Correction(CorrectionRefusal::NotStanding {
                retired: correction.retired,
                by: correction.by,
            }));
        }
        let answer = self.core.step(&Command::RevokeCorrection(correction))?;
        self.run_until_idle()?;
        Ok(answer)
    }

    /// Checks a correction against the index.
    fn allow_correction(&self, correction: &Correction) -> Result<(), EngineError> {
        let refuse = |refusal| Err(EngineError::Correction(refusal));
        let Some(retired) = self.record(correction.retired)? else {
            return refuse(CorrectionRefusal::UnknownRetired(correction.retired));
        };
        let Some(successor) = self.record(correction.by)? else {
            return refuse(CorrectionRefusal::UnknownSuccessor(correction.by));
        };
        if let Some(by) = retired.superseded_by {
            let retired = correction.retired;
            return refuse(CorrectionRefusal::AlreadyRetired { retired, by });
        }
        if let Some(by) = successor.superseded_by {
            let successor = correction.by;
            return refuse(CorrectionRefusal::SuccessorRetired { successor, by });
        }
        if is_full(&successor) {
            return refuse(CorrectionRefusal::SuccessorFull(correction.by));
        }
        Ok(())
    }
}

/// True when the record names as many superseded objects as it may.
fn is_full(record: &ObjectRecord) -> bool {
    u64::try_from(record.supersedes.len()).map_or(true, |count| count >= SUPERSEDES_MAX)
}
