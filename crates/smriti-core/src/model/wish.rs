//! Wishes: what the archive asks the world to do. Every wish is idempotent and is given out
//! before it is done; its answer comes back as `Command::Answer`.

use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{DurationMs, Epoch, RecordNo, TimeMs, WishId};
use crate::model::compare::PeerId;

/// Where the bytes of a write come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The file offered at the pick-up place.
    Incoming,
    /// A copy at another place.
    Place(PlaceId),
}

/// The order a scan of the index asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ScanOrder {
    /// Objects below their copies target: fewest valid copies first, then the oldest check
    /// (`repair_rank`).
    Repair,
    /// Objects with a copy due for a check (`check_due`), by object id after the cursor: a
    /// rotating scrub with a maximum interval.
    Check,
    /// Objects with a verified copy at `place` read before `requested`
    /// (`wants_place_check`), by object id after the cursor: a person asked for every copy at
    /// the place to be checked now (`Command::CheckPlace`).
    Place {
        /// The place.
        place: PlaceId,
        /// When the check was asked for.
        requested: TimeMs,
    },
}

/// What is wished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WishKind {
    /// Read the journals of every reachable place and send them as `Command::Merge`.
    ReadJournals,
    /// Write the object's bytes from `source` into a new temporary file at `place`, never over
    /// a file. The temporary file is named by this wish's id.
    WriteTemp {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
        /// Where the bytes come from.
        source: Source,
    },
    /// Flush the temporary file of the write `temp` to the medium (fsync).
    SyncFile {
        /// The place.
        place: PlaceId,
        /// The `WriteTemp` wish that made the file.
        temp: WishId,
    },
    /// Give the temporary file its final name without replacing any file (no-replace rename,
    /// or a conditional create).
    Publish {
        /// The place.
        place: PlaceId,
        /// The `WriteTemp` wish that made the file.
        temp: WishId,
        /// The object.
        object: ObjectId,
    },
    /// Flush the object's folder (fsync of the directory).
    SyncFolder {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
    },
    /// Read the copy just written back and hash it.
    ReadBack {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
    },
    /// Read a copy from the medium and hash it.
    Check {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
    },
    /// Move a damaged copy's file aside, keeping it.
    SetAside {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
    },
    /// Hold the copy for `duration`, measured by the holder on its own monotonic clock: refuse
    /// its removal until then.
    Hold {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
        /// The duration asked.
        duration: DurationMs,
    },
    /// Remove the copy, refusing if the copy is held there, and not at all once `not_after`
    /// has come on the host's monotonic clock that gives the archive its moments.
    Remove {
        /// The place.
        place: PlaceId,
        /// The object.
        object: ObjectId,
        /// The last moment the removal may run.
        not_after: TimeMs,
    },
    /// Append a sealed record to the place's journal and flush it. Done if the place has the
    /// same bytes under that number already.
    AppendJournal {
        /// The place.
        place: PlaceId,
        /// The record's number.
        number: RecordNo,
        /// The record's bytes on disk.
        bytes: Vec<u8>,
    },
    /// Bring the place's journal up to `through`, copying records from places that have them.
    ShipJournal {
        /// The place.
        place: PlaceId,
        /// The last record it should hold.
        through: RecordNo,
    },
    /// Ask the index for objects in `order`.
    Scan {
        /// The order.
        order: ScanOrder,
        /// Only objects after this id (for the check order).
        after: Option<ObjectId>,
        /// The most objects to give.
        limit: u32,
        /// The moment to judge by.
        as_of: TimeMs,
        /// The attached places: only copies there count as due for a check, and only objects a
        /// write among them would help are given for repair.
        at_places: Vec<PlaceId>,
    },
    /// Ask the index for an object's record.
    Fetch {
        /// The object.
        object: ObjectId,
    },
    /// Remove temporary files at the place made by runs before `keep`; no receipt ever names a
    /// temporary file.
    CleanTemps {
        /// The place.
        place: PlaceId,
        /// The current run.
        keep: Epoch,
    },
    /// Forget a wish: its answer is no longer wanted. Has no answer itself.
    Forget {
        /// The wish.
        wish: WishId,
    },
    /// Compare this archive's index with another engine's, as (object id, state) pairs
    /// (`compare_entry`), and answer with `Compared`: the objects the other engine holds that
    /// this one does not know, in id order after `after`, at most `limit`, and the tally of the
    /// whole difference.
    Compare {
        /// The other engine.
        peer: PeerId,
        /// Only objects after this id.
        after: Option<ObjectId>,
        /// The most objects to name.
        limit: u32,
    },
    /// Bring an object from another engine to the pick-up place, verified piece by piece and
    /// whole by its SHA-256, and offer it with `Command::Accept`. Answered `Done` once offered.
    Pull {
        /// The other engine.
        peer: PeerId,
        /// The object.
        object: ObjectId,
    },
}

/// A wish with its id and the moment it is given up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    /// Its id.
    pub id: WishId,
    /// When it is given up if no answer came.
    pub deadline: TimeMs,
    /// What is wished.
    pub kind: WishKind,
}

impl WishKind {
    /// The place the wish goes to, if one.
    #[must_use]
    pub fn place(&self) -> Option<PlaceId> {
        match self {
            WishKind::WriteTemp { place, .. }
            | WishKind::SyncFile { place, .. }
            | WishKind::Publish { place, .. }
            | WishKind::SyncFolder { place, .. }
            | WishKind::ReadBack { place, .. }
            | WishKind::Check { place, .. }
            | WishKind::SetAside { place, .. }
            | WishKind::Hold { place, .. }
            | WishKind::Remove { place, .. }
            | WishKind::AppendJournal { place, .. }
            | WishKind::ShipJournal { place, .. }
            | WishKind::CleanTemps { place, .. } => Some(*place),
            WishKind::ReadJournals
            | WishKind::Scan { .. }
            | WishKind::Fetch { .. }
            | WishKind::Forget { .. }
            | WishKind::Compare { .. }
            | WishKind::Pull { .. } => None,
        }
    }
}
