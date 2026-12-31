//! The answer to a command, and the faults of the world met in a step.

use crate::base::fault::InternalFault;
use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::WishId;
use crate::model::answer::WishFailure;
use crate::model::correction::CorrectionProblem;
use crate::model::label::LabelProblem;
use crate::model::places::DeclarationProblem;
use crate::model::record::RecordError;

/// The classes of work the scheduler serves, each with its own queue and share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkClass {
    /// Objects offered.
    New,
    /// A person's requests, such as an approved removal.
    Person,
    /// Objects below their copies target.
    Repair,
    /// Copies due for a routine check.
    Check,
}

impl WorkClass {
    /// Every class, in the order of the settings' shares.
    pub const ALL: [WorkClass; 4] = [
        WorkClass::New,
        WorkClass::Person,
        WorkClass::Repair,
        WorkClass::Check,
    ];
}

/// Why a command was refused. A refused command changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Refused {
    /// The command does not fit its own limits; the text names which.
    Malformed(&'static str),
    /// The class's queue is full: backpressure, never growth.
    QueueFull(WorkClass),
    /// The journal holds as many pending facts as it may; try again after a commit.
    JournalBusy,
    /// The journals are still being read.
    NotOpen,
    /// Journals are read only at opening.
    NotReading,
    /// The merge stopped for a person; only `Decision::Resume` is taken.
    Stopped,
    /// `Resume` when nothing stopped.
    NotStopped,
    /// The place is not declared.
    UnknownPlace,
    /// A declaration that does not fit the table.
    Declaration(DeclarationProblem),
    /// Removal from a place that is mostly away is never automatic.
    OfflineOnly,
    /// No wish in flight has this id: it was answered, given up, or never made.
    UnknownWish,
    /// The answer is not one this kind of wish can have.
    WrongAnswer,
    /// A correction that does not fit its own limits.
    Correction(CorrectionProblem),
    /// A comparison with another engine runs already; one runs at a time.
    Comparing,
    /// Labels that do not keep their limits.
    Label(LabelProblem),
}

/// The answer to a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Taken.
    Taken,
    /// Taken before; nothing changed.
    AlreadyHad,
    /// Refused; nothing changed.
    Refused(Refused),
    /// The archive met a broken rule of its own and gives out nothing until opened again.
    Fault(InternalFault),
}

/// A fault of the world met in a step. The step completes all the same (guarantee 13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// A wish failed.
    WishFailed {
        /// The wish.
        wish: WishId,
        /// Why.
        failure: WishFailure,
    },
    /// A wish was given up at its deadline.
    TimedOut {
        /// The wish.
        wish: WishId,
    },
    /// A place's holder restarted: its holds are unknown, never taken as expired.
    HoldUnknown {
        /// The place.
        place: PlaceId,
    },
    /// A reading of a journal record was unreadable or torn, and left out.
    BadCandidate {
        /// The place it came from.
        place: PlaceId,
        /// Why.
        error: RecordError,
    },
    /// Writing a copy at a place was given up for this stay of the object in the window.
    WriteGivenUp {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
    /// An approved removal cannot run yet; the text names the missing proof.
    RemovalWaiting {
        /// The object.
        object: ObjectId,
        /// What is missing.
        reason: &'static str,
    },
    /// The index has no record of an object asked for.
    UnknownObject {
        /// The object.
        object: ObjectId,
    },
}
