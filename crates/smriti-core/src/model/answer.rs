//! Answers to wishes.

use crate::base::ids::ObjectId;
use crate::base::units::DurationMs;
use crate::model::compare::CompareTally;
use crate::model::object::ObjectRecord;

/// Why a wish failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum WishFailure {
    /// The place could not be reached.
    Unreachable,
    /// The place answered with an input or output error.
    Io,
    /// The place is full.
    Full,
    /// The flush to the medium failed: the content is unknown and is written again from its
    /// source, never retried and trusted.
    FlushFailed,
    /// The place refused: a hold refused, a removal of a held copy, or a removal too late.
    Refused,
    /// The place's journal holds another record under that number.
    JournalConflict,
}

/// The answer to one wish.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WishAnswer {
    /// Done, for wishes with nothing to say.
    Done,
    /// The file got its final name.
    Published,
    /// A file of that name with the same bytes was there already.
    AlreadyThere,
    /// A file of that name with other bytes is there: it is never replaced.
    Mismatch,
    /// The bytes read hash to this.
    Hashed(ObjectId),
    /// The place answered and has no such file.
    NotFound,
    /// The hold is granted for `duration` on the holder's clock.
    Held {
        /// The duration granted.
        duration: DurationMs,
        /// The holder's boot number.
        holder_boot: u64,
    },
    /// The copy was removed.
    Removed,
    /// Objects of a scan, in its order.
    Scanned {
        /// The objects.
        objects: Vec<ObjectId>,
        /// True when the order has no more after these.
        end: bool,
    },
    /// The index's record of an object; none when it has none.
    Fetched(Option<ObjectRecord>),
    /// A page of a comparison: objects the other engine holds that this one does not know, in
    /// id order.
    Compared {
        /// The objects, at most the wish's limit.
        missing_here: Vec<ObjectId>,
        /// True when no page follows.
        end: bool,
        /// The tally of the whole difference.
        tally: CompareTally,
    },
    /// The wish failed.
    Failed(WishFailure),
}
