//! Commands: everything the world tells the archive. Each comes with its moment.

use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{ByteCount, RecordNo, WishId};
use crate::model::answer::WishAnswer;
use crate::model::attributes::{DeviceGroup, PlaceAttributes};
use crate::model::compare::PeerId;
use crate::model::correction::Correction;
use crate::model::domain::{DomainDeclaration, PlaceDeclaration};
use crate::model::fact::ForeignDigest;
use crate::model::governance::fact::GovernanceFact;
use crate::model::label::LabelChange;

/// An object offered at the pick-up place, to be accepted or derived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incoming {
    /// The SHA-256 of the whole file, by the edge.
    pub object: ObjectId,
    /// Its size.
    pub size: ByteCount,
    /// The object it was derived from, for a derived object: a new object, linked.
    pub derived_from: Option<ObjectId>,
    /// Hashes by other methods, checked by the adapter.
    pub foreign: Vec<ForeignDigest>,
}

/// A person's decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Approve the removal of the copy at `place`. It runs only with proof (guarantee 5).
    ApproveRemoval {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
    /// Hold the object: no copy of it is removed.
    Hold {
        /// The object.
        object: ObjectId,
    },
    /// Release a hold.
    Release {
        /// The object.
        object: ObjectId,
    },
    /// Correct the object's origin.
    Link {
        /// The object.
        object: ObjectId,
        /// Its origin, or none.
        derived_from: Option<ObjectId>,
    },
    /// Withdraw the object: hide it, remove nothing.
    Withdraw {
        /// The object.
        object: ObjectId,
    },
    /// Go on after a merge stopped for a person, writing from now on under `writer`, a new
    /// UUID. The records the stop held stay on disk untouched.
    Resume {
        /// The new writer id.
        writer: PlaceId,
    },
}

/// A place came or went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceChange {
    /// The place is reachable. `holder_boot` changes each time the place's holder restarts; a
    /// change makes every hold it gave unknown.
    Attached {
        /// The place.
        place: PlaceId,
        /// The holder's boot number.
        holder_boot: u64,
    },
    /// The place is not reachable. Its copies are away, never missing.
    Away {
        /// The place.
        place: PlaceId,
    },
}

/// One reading of a journal record from one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// The place it was read from.
    pub place: PlaceId,
    /// Its bytes on disk.
    pub bytes: Vec<u8>,
}

/// The journals of every place at hand, merged by the edge into rounds in order of
/// (record number, writer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MergeInput {
    /// Every reading of one record.
    Round {
        /// The record number all candidates claim.
        number: RecordNo,
        /// The writer all candidates claim.
        writer: PlaceId,
        /// The readings, one per place.
        candidates: Vec<Candidate>,
    },
    /// No more records.
    End,
}

/// What the world tells the archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// Accept an object (or a derived one).
    Accept(Incoming),
    /// The answer to a wish.
    Answer {
        /// The wish.
        wish: WishId,
        /// Its answer.
        answer: WishAnswer,
    },
    /// A person's decision.
    Decide(Decision),
    /// A place came or went.
    Place(PlaceChange),
    /// A person declares a domain node.
    DeclareDomain(DomainDeclaration),
    /// A person declares a place.
    DeclarePlace(PlaceDeclaration),
    /// A person declares a place's medium and offline mark, replacing an earlier declaration.
    DescribePlace(PlaceAttributes),
    /// A person declares that several disks form one device.
    GroupDevices(DeviceGroup),
    /// A person or a sender changes an object's labels.
    Label(LabelChange),
    /// The journals read at opening.
    Merge(MergeInput),
    /// A person's correction: one object supersedes another.
    Correct(Correction),
    /// A person revokes the correction that stands: the retired object is current again.
    RevokeCorrection(Correction),
    /// Time passed.
    Tick,
    /// Compare with another engine and pull the objects only it holds.
    Compare {
        /// The other engine.
        peer: PeerId,
    },
    /// A governance fact the host decided: policy, a hold, retention, a removal authorized,
    /// a certificate. The core checks its limits and journals it.
    Govern(GovernanceFact),
    /// A person asks for every copy at the place to be checked now (for example a removable
    /// volume that came back): each copy read before this moment falls due, and the objects
    /// come in as a person's requests, through the scheduler.
    CheckPlace(PlaceId),
    /// A host read the copy of `object` at `place` and found it was not what its name says, or
    /// could not read it: that one copy falls due for the archive's own check now, as a
    /// person's request. Nothing else at the place is checked.
    CheckCopy {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
}
