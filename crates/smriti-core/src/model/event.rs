//! Events: what the archive did, numbered from 1 without holes in one run. A committed record's
//! facts come out in a `Committed` event; the index folds them.

use crate::base::ids::{ObjectId, PlaceId, RecordHash};
use crate::base::units::{Epoch, RecordNo, Seq, TimeMs};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::compare::{CompareTally, PeerId};
use crate::model::fact::Fact;

/// Why a merge stopped for a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Two places hold different records under one (number, writer), or a record does not
    /// follow its writer's record before it.
    Conflict {
        /// The number.
        number: RecordNo,
        /// The writer.
        writer: PlaceId,
    },
    /// A record's writer has a record before it that no place has: it and what follows are
    /// held, not applied.
    Gap {
        /// The writer.
        writer: PlaceId,
        /// The number of the missing record.
        missing: RecordNo,
    },
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventKind {
    /// The journals are merged and the archive runs.
    Opened {
        /// This run.
        epoch: Epoch,
        /// The writer it writes under.
        writer: PlaceId,
    },
    /// A record read at opening was taken; the index folds its facts.
    Replayed {
        /// The record.
        number: RecordNo,
        /// Its writer.
        writer: PlaceId,
        /// Its hash.
        hash: RecordHash,
        /// Its facts.
        facts: Vec<Fact>,
    },
    /// The merge stopped for a person.
    Stopped(Stop),
    /// A person let the archive go on under a new writer.
    Resumed {
        /// The new writer.
        writer: PlaceId,
    },
    /// A record is held by enough places: its facts count.
    Committed {
        /// The record.
        number: RecordNo,
        /// Its hash.
        hash: RecordHash,
        /// Its facts.
        facts: Vec<Fact>,
    },
    /// A copy is durable and journaled. `first` for the copy that accepted the object.
    Receipt {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
        /// True for the object's first copy.
        first: bool,
    },
    /// An object offered again was accepted before; nothing is written.
    AlreadyAccepted {
        /// The object.
        object: ObjectId,
    },
    /// An object could not be written anywhere; it stays at the pick-up place.
    NotAccepted {
        /// The object.
        object: ObjectId,
    },
    /// A removal's answer came after the last moment its holds covered. The copy is gone and
    /// recorded so; the edge broke its contract.
    RemovalLate {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
    /// A comparison with another engine ended: every page was pulled (`complete`), or a page
    /// failed or was given up.
    Compared {
        /// The other engine.
        peer: PeerId,
        /// The tally of the last page.
        tally: CompareTally,
        /// Pulls answered `Done`.
        pulled: u64,
        /// True when every page was taken.
        complete: bool,
    },
}

/// A numbered event.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Its number.
    pub seq: Seq,
    /// Its moment.
    pub at: TimeMs,
    /// What happened.
    pub kind: EventKind,
}

impl Encode for Stop {
    fn encode(&self, out: &mut Encoder) {
        match self {
            Stop::Conflict { number, writer } => {
                out.tag(0);
                number.encode(out);
                writer.encode(out);
            }
            Stop::Gap { writer, missing } => {
                out.tag(1);
                writer.encode(out);
                missing.encode(out);
            }
        }
    }
}

impl Encode for EventKind {
    fn encode(&self, out: &mut Encoder) {
        match self {
            EventKind::Opened { epoch, writer } => {
                out.tag(0);
                epoch.encode(out);
                writer.encode(out);
            }
            EventKind::Replayed {
                number,
                writer,
                hash,
                facts,
            } => {
                out.tag(1);
                number.encode(out);
                writer.encode(out);
                hash.encode(out);
                out.list(facts);
            }
            EventKind::Stopped(stop) => {
                out.tag(2);
                stop.encode(out);
            }
            EventKind::Resumed { writer } => {
                out.tag(3);
                writer.encode(out);
            }
            EventKind::Committed { .. }
            | EventKind::Receipt { .. }
            | EventKind::AlreadyAccepted { .. }
            | EventKind::NotAccepted { .. }
            | EventKind::RemovalLate { .. } => encode_running(self, out),
            EventKind::Compared { .. } => encode_compared(self, out),
        }
    }
}

/// Writes the events of a running archive.
fn encode_running(kind: &EventKind, out: &mut Encoder) {
    match kind {
        EventKind::Committed {
            number,
            hash,
            facts,
        } => {
            out.tag(4);
            number.encode(out);
            hash.encode(out);
            out.list(facts);
        }
        EventKind::Receipt {
            object,
            place,
            first,
        } => {
            out.tag(5);
            object.encode(out);
            place.encode(out);
            out.bool(*first);
        }
        EventKind::AlreadyAccepted { object } => {
            out.tag(6);
            object.encode(out);
        }
        EventKind::NotAccepted { object } => {
            out.tag(7);
            object.encode(out);
        }
        EventKind::RemovalLate { object, place } => {
            out.tag(8);
            object.encode(out);
            place.encode(out);
        }
        EventKind::Opened { .. }
        | EventKind::Replayed { .. }
        | EventKind::Stopped(_)
        | EventKind::Resumed { .. }
        | EventKind::Compared { .. } => {}
    }
}

/// Writes the end of a comparison with another engine.
fn encode_compared(kind: &EventKind, out: &mut Encoder) {
    if let EventKind::Compared {
        peer,
        tally,
        pulled,
        complete,
    } = kind
    {
        out.tag(9);
        peer.encode(out);
        tally.encode(out);
        out.u64(*pulled);
        out.bool(*complete);
    }
}

impl Encode for Event {
    fn encode(&self, out: &mut Encoder) {
        self.seq.encode(out);
        self.at.encode(out);
        self.kind.encode(out);
    }
}
