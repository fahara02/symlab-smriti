//! Every way a sync can stop, in one closed enum, each with its path forward. Nothing in this
//! crate panics or returns a string: a frame that does not decode is a `WireError`, a
//! comparison ends with a `CompareEnd`, a transfer with a `Verdict`; each that is not success
//! maps to a `SyncStop` here, and each stop says whether to retry, resume from a piece, give up
//! on this peer, or ask a person.

use smriti_core::ObjectId;

use crate::compare::CompareEnd;
use crate::transfer::{Rejection, Verdict};
use crate::wire::WireError;

/// What to do after a stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathForward {
    /// Try again as it was; nothing taken is lost (the asker keeps its cells, the receiver its
    /// verified pieces).
    Retry,
    /// Go on from this piece: every piece before it is verified and written.
    ResumeFromPiece(u32),
    /// Give up on this object from this peer; the next comparison finds it again.
    GiveUp,
    /// Stop for a person: the engines disagree in a way bytes cannot settle.
    AskPerson,
}

/// Every way a sync can stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncStop {
    /// The line was silent past the resend time (a cut): wants and asks are sent again.
    Cut,
    /// A frame was damaged on the line or does not fit its limits; it is dropped.
    BadFrame(WireError),
    /// The teller's or the asker's set changed during the comparison; it starts again.
    SnapshotChanged,
    /// The difference is larger than the comparison may name at once.
    TooManyDifferences,
    /// A piece failed its proof; it is asked again.
    BadPiece {
        /// The object.
        object: ObjectId,
        /// The pieces verified before it.
        verified: u32,
    },
    /// Too many pieces of one object failed their proof (a lying or damaged peer).
    BadPieces {
        /// The object.
        object: ObjectId,
    },
    /// The peer's piece size is not the one both sides' limits give: the two disagree.
    PeerDisagrees {
        /// The object.
        object: ObjectId,
    },
    /// Every piece proved, and the whole does not hash to the id: the peer's copy is damaged.
    WholeHash {
        /// The object.
        object: ObjectId,
    },
    /// The peer no longer holds the object.
    NoSuchObject {
        /// The object.
        object: ObjectId,
    },
    /// Both engines hold the object with different manifests.
    ManifestsDiffer {
        /// The object.
        object: ObjectId,
    },
}

impl SyncStop {
    /// The path forward from this stop.
    #[must_use]
    pub fn path(&self) -> PathForward {
        match self {
            SyncStop::Cut | SyncStop::BadFrame(_) | SyncStop::SnapshotChanged => PathForward::Retry,
            SyncStop::BadPiece { verified, .. } => PathForward::ResumeFromPiece(*verified),
            SyncStop::BadPieces { .. } | SyncStop::WholeHash { .. } => PathForward::GiveUp,
            SyncStop::NoSuchObject { .. } => PathForward::GiveUp,
            SyncStop::TooManyDifferences
            | SyncStop::PeerDisagrees { .. }
            | SyncStop::ManifestsDiffer { .. } => PathForward::AskPerson,
        }
    }

    /// The stop of a comparison's end; none for a decoded one.
    #[must_use]
    pub fn of_compare(end: CompareEnd) -> Option<SyncStop> {
        match end {
            CompareEnd::Decoded => None,
            CompareEnd::TooManyDifferences => Some(SyncStop::TooManyDifferences),
        }
    }

    /// The stop of a transfer's verdict; none for an accepted object.
    #[must_use]
    pub fn of_verdict(object: ObjectId, verdict: Verdict) -> Option<SyncStop> {
        match verdict {
            Verdict::Accepted => None,
            Verdict::NoSuch => Some(SyncStop::NoSuchObject { object }),
            Verdict::Rejected(Rejection::BadHeader) => Some(SyncStop::PeerDisagrees { object }),
            Verdict::Rejected(Rejection::BadPieces) => Some(SyncStop::BadPieces { object }),
            Verdict::Rejected(Rejection::WholeHash) => Some(SyncStop::WholeHash { object }),
        }
    }
}

impl From<WireError> for SyncStop {
    fn from(error: WireError) -> SyncStop {
        SyncStop::BadFrame(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-SYNC-015
    #[test]
    fn every_stop_has_its_path_forward() {
        let object = ObjectId([1; 32]);
        let cases = [
            (SyncStop::Cut, PathForward::Retry),
            (SyncStop::from(WireError::Tag), PathForward::Retry),
            (SyncStop::SnapshotChanged, PathForward::Retry),
            (
                SyncStop::BadPiece {
                    object,
                    verified: 4,
                },
                PathForward::ResumeFromPiece(4),
            ),
            (SyncStop::BadPieces { object }, PathForward::GiveUp),
            (SyncStop::WholeHash { object }, PathForward::GiveUp),
            (SyncStop::NoSuchObject { object }, PathForward::GiveUp),
            (SyncStop::TooManyDifferences, PathForward::AskPerson),
            (SyncStop::PeerDisagrees { object }, PathForward::AskPerson),
            (SyncStop::ManifestsDiffer { object }, PathForward::AskPerson),
        ];
        for (stop, path) in cases {
            assert_eq!(stop.path(), path, "{stop:?}");
        }
        assert_eq!(SyncStop::of_compare(CompareEnd::Decoded), None);
        let rejected = Verdict::Rejected(Rejection::BadHeader);
        assert_eq!(
            SyncStop::of_verdict(object, rejected),
            Some(SyncStop::PeerDisagrees { object })
        );
        assert_eq!(SyncStop::of_verdict(object, Verdict::Accepted), None);
    }
}
