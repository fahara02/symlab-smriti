//! The object record: what the index holds of one object, and how one fact changes it. The live
//! index and the one rebuilt from files fold the same facts with this one function, so they can
//! be compared byte for byte (guarantee 6). A copy's state changes only by a fact, and a fact
//! about a copy wins only over an older one: a missing copy is revived only by a newer check
//! (guarantee 1).

use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{ByteCount, TimeMs};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::correction::Correction;
use crate::model::fact::{CheckOutcome, Fact, ForeignDigest};
use crate::model::governance::object::ObjectGovernance;

/// The state of one copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyState {
    /// Read and hashed whole at this moment: written and read back, or checked.
    Verified {
        /// When the read began.
        at: TimeMs,
    },
    /// Found with other bytes at this moment.
    Damaged {
        /// When the read began.
        at: TimeMs,
    },
    /// Not found by a place that answered, at this moment. Away is never missing.
    Missing {
        /// When the read began.
        at: TimeMs,
    },
    /// A damaged file moved aside and kept; the place may be written again.
    SetAside,
    /// Removed by a recorded decision. Permanent.
    Removed,
}

impl CopyState {
    /// The moment of the read this state comes from; none for set aside and removed.
    #[must_use]
    pub const fn at(self) -> Option<TimeMs> {
        match self {
            CopyState::Verified { at } | CopyState::Damaged { at } | CopyState::Missing { at } => {
                Some(at)
            }
            CopyState::SetAside | CopyState::Removed => None,
        }
    }
}

/// One copy of an object at one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyRecord {
    /// The place.
    pub place: PlaceId,
    /// Its state.
    pub state: CopyState,
}

/// Everything the index holds of one object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectRecord {
    /// The object.
    pub object: ObjectId,
    /// Its size.
    pub size: ByteCount,
    /// The object it was derived from, as last corrected.
    pub derived_from: Option<ObjectId>,
    /// Hashes by other methods.
    pub foreign: Vec<ForeignDigest>,
    /// True once a person withdrew it.
    pub withdrawn: bool,
    /// True while a person holds it: none of its copies is removed.
    pub held: bool,
    /// Its copies, by place, each place once.
    pub copies: Vec<CopyRecord>,
    /// Places whose copy a person approved to remove, not yet removed; sorted.
    pub approvals: Vec<PlaceId>,
    /// Open witnesses of removals: (witness, removal), sorted.
    pub witnesses: Vec<(PlaceId, PlaceId)>,
    /// Named holds, retention, the removal authorized and the certificates.
    pub governance: Box<ObjectGovernance>,
    /// The object that supersedes this one, once a person corrected it: retired, hidden from
    /// views, kept.
    pub superseded_by: Option<ObjectId>,
    /// The objects this one supersedes; sorted.
    pub supersedes: Vec<ObjectId>,
}

impl ObjectRecord {
    /// A record for an object just accepted, with no copy yet.
    #[must_use]
    pub fn new(object: ObjectId, size: ByteCount, derived_from: Option<ObjectId>) -> ObjectRecord {
        ObjectRecord {
            object,
            size,
            derived_from,
            foreign: Vec::new(),
            withdrawn: false,
            held: false,
            copies: Vec::new(),
            approvals: Vec::new(),
            witnesses: Vec::new(),
            governance: Box::default(),
            superseded_by: None,
            supersedes: Vec::new(),
        }
    }

    /// True when views show the object: neither withdrawn nor retired by a correction.
    #[must_use]
    pub fn is_current(&self) -> bool {
        !self.withdrawn && self.superseded_by.is_none()
    }

    /// The record an `Accepted` fact starts; none for any other fact.
    #[must_use]
    pub fn from_accepted(fact: &Fact) -> Option<ObjectRecord> {
        let Fact::Accepted {
            object,
            size,
            derived_from,
            foreign,
        } = fact
        else {
            return None;
        };
        let mut record = ObjectRecord::new(*object, *size, *derived_from);
        record.foreign.clone_from(foreign);
        Some(record)
    }

    /// The state of the copy at `place`, if the record has one.
    #[must_use]
    pub fn copy_at(&self, place: PlaceId) -> Option<CopyState> {
        self.copies
            .iter()
            .find(|copy| copy.place == place)
            .map(|copy| copy.state)
    }

    /// Changes the record by one fact about its object. Facts about another object, and facts
    /// older than the state they would replace, change nothing.
    pub fn apply(&mut self, fact: &Fact) {
        if !fact.concerns(self.object) {
            return;
        }
        match fact {
            Fact::Stored { place, at, .. } => {
                self.copy_seen(*place, CopyState::Verified { at: *at })
            }
            Fact::Checked {
                place, outcome, at, ..
            } => self.copy_seen(*place, checked_state(*outcome, *at)),
            Fact::SetAside { place, .. } => self.set_aside(*place),
            Fact::Removed { place, .. } => self.removed(*place),
            Fact::DomainDeclared(_)
            | Fact::PlaceDeclared(_)
            | Fact::Accepted { .. }
            | Fact::Linked { .. }
            | Fact::Withdrawn { .. }
            | Fact::Held { .. }
            | Fact::Released { .. }
            | Fact::RemovalApproved { .. }
            | Fact::Witnessed { .. }
            | Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_)
            | Fact::Labelled(_) => self.decided(fact),
            Fact::Governance(governance) => self.governance.apply(governance),
            Fact::Corrected(correction) => self.corrected(correction),
            Fact::CorrectionRevoked(correction) => self.correction_revoked(correction),
        }
    }

    /// Applies a person's decision.
    fn decided(&mut self, fact: &Fact) {
        match fact {
            Fact::Linked { derived_from, .. } => self.derived_from = *derived_from,
            Fact::Withdrawn { .. } => self.withdrawn = true,
            Fact::Held { .. } => self.held = true,
            Fact::Released { .. } => self.held = false,
            Fact::RemovalApproved { place, .. } => self.approve(*place),
            Fact::Witnessed {
                witness, removal, ..
            } => insert_sorted(&mut self.witnesses, (*witness, *removal)),
            Fact::DomainDeclared(_)
            | Fact::PlaceDeclared(_)
            | Fact::Accepted { .. }
            | Fact::Stored { .. }
            | Fact::Checked { .. }
            | Fact::SetAside { .. }
            | Fact::Removed { .. }
            | Fact::Governance(_)
            | Fact::Corrected(_)
            | Fact::CorrectionRevoked(_)
            | Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_)
            | Fact::Labelled(_) => {}
        }
    }

    /// Applies a correction: the retired object learns its successor (the first correction
    /// stands), the successor learns what it supersedes. Copies are never touched.
    fn corrected(&mut self, correction: &Correction) {
        if correction.retired == correction.by {
            return;
        }
        if correction.retired == self.object && self.superseded_by.is_none() {
            self.superseded_by = Some(correction.by);
        }
        if correction.by == self.object {
            insert_sorted(&mut self.supersedes, correction.retired);
        }
    }

    /// Revokes the correction that stands: the retired object is current again and forgets its
    /// successor, the successor forgets it. A revocation that names another correction than
    /// the one standing changes nothing.
    fn correction_revoked(&mut self, correction: &Correction) {
        if correction.retired == self.object && self.superseded_by == Some(correction.by) {
            self.superseded_by = None;
        }
        if correction.by == self.object {
            self.supersedes
                .retain(|retired| *retired != correction.retired);
        }
    }

    /// A read of the copy at `place` found `state`. It wins only over an older read, never over
    /// a removal; any read of a set-aside place is newer than the setting aside.
    fn copy_seen(&mut self, place: PlaceId, state: CopyState) {
        let Some(new_at) = state.at() else {
            return;
        };
        match self.copies.iter_mut().find(|copy| copy.place == place) {
            None => self.insert_copy(CopyRecord { place, state }),
            Some(copy) => {
                let replaces = match copy.state {
                    CopyState::Removed => false,
                    CopyState::SetAside => true,
                    CopyState::Verified { at }
                    | CopyState::Damaged { at }
                    | CopyState::Missing { at } => new_at > at,
                };
                if replaces {
                    copy.state = state;
                }
            }
        }
    }

    /// The damaged copy at `place` was moved aside.
    fn set_aside(&mut self, place: PlaceId) {
        if let Some(copy) = self.copies.iter_mut().find(|copy| copy.place == place)
            && matches!(copy.state, CopyState::Damaged { .. })
        {
            copy.state = CopyState::SetAside;
        }
    }

    /// The copy at `place` was removed by decision: a permanent tombstone.
    fn removed(&mut self, place: PlaceId) {
        match self.copies.iter_mut().find(|copy| copy.place == place) {
            Some(copy) => copy.state = CopyState::Removed,
            None => self.insert_copy(CopyRecord {
                place,
                state: CopyState::Removed,
            }),
        }
        self.approvals.retain(|approved| *approved != place);
        self.witnesses.retain(|(_, removal)| *removal != place);
    }

    /// A removal at `place` was approved, unless its copy is gone already.
    fn approve(&mut self, place: PlaceId) {
        if self.copy_at(place) != Some(CopyState::Removed) {
            insert_sorted(&mut self.approvals, place);
        }
    }

    /// Adds a copy, keeping the copies sorted by place.
    fn insert_copy(&mut self, copy: CopyRecord) {
        let at = self
            .copies
            .partition_point(|other| other.place < copy.place);
        self.copies.insert(at, copy);
    }
}

/// The copy state a check's outcome gives.
const fn checked_state(outcome: CheckOutcome, at: TimeMs) -> CopyState {
    match outcome {
        CheckOutcome::Intact => CopyState::Verified { at },
        CheckOutcome::Damaged => CopyState::Damaged { at },
        CheckOutcome::Missing => CopyState::Missing { at },
    }
}

/// Inserts `value` into the sorted `list` unless it is there.
fn insert_sorted<T: Ord>(list: &mut Vec<T>, value: T) {
    if let Err(at) = list.binary_search(&value) {
        list.insert(at, value);
    }
}

impl Encode for CopyState {
    fn encode(&self, out: &mut Encoder) {
        match self {
            CopyState::Verified { at } => timed(out, 0, *at),
            CopyState::Damaged { at } => timed(out, 1, *at),
            CopyState::Missing { at } => timed(out, 2, *at),
            CopyState::SetAside => out.tag(3),
            CopyState::Removed => out.tag(4),
        }
    }
}

/// Writes a tag and a moment.
fn timed(out: &mut Encoder, tag: u8, at: TimeMs) {
    out.tag(tag);
    at.encode(out);
}

impl Decode for CopyState {
    fn decode(input: &mut Decoder<'_>) -> Result<CopyState, DecodeError> {
        let position = input.position();
        match input.tag()? {
            0 => TimeMs::decode(input).map(|at| CopyState::Verified { at }),
            1 => TimeMs::decode(input).map(|at| CopyState::Damaged { at }),
            2 => TimeMs::decode(input).map(|at| CopyState::Missing { at }),
            3 => Ok(CopyState::SetAside),
            4 => Ok(CopyState::Removed),
            _ => Err(DecodeError::BadTag { at: position }),
        }
    }
}

impl Encode for CopyRecord {
    fn encode(&self, out: &mut Encoder) {
        self.place.encode(out);
        self.state.encode(out);
    }
}

impl Decode for CopyRecord {
    fn decode(input: &mut Decoder<'_>) -> Result<CopyRecord, DecodeError> {
        Ok(CopyRecord {
            place: PlaceId::decode(input)?,
            state: CopyState::decode(input)?,
        })
    }
}

/// A witness pair as encoded: the witness, then the removal.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct WitnessPair(PlaceId, PlaceId);

impl Encode for WitnessPair {
    fn encode(&self, out: &mut Encoder) {
        self.0.encode(out);
        self.1.encode(out);
    }
}

impl Decode for WitnessPair {
    fn decode(input: &mut Decoder<'_>) -> Result<WitnessPair, DecodeError> {
        Ok(WitnessPair(
            PlaceId::decode(input)?,
            PlaceId::decode(input)?,
        ))
    }
}

impl Encode for ObjectRecord {
    fn encode(&self, out: &mut Encoder) {
        self.object.encode(out);
        self.size.encode(out);
        out.option(self.derived_from.as_ref());
        out.list(&self.foreign);
        out.bool(self.withdrawn);
        out.bool(self.held);
        out.list(&self.copies);
        out.list(&self.approvals);
        let pairs: Vec<WitnessPair> = self
            .witnesses
            .iter()
            .map(|(witness, removal)| WitnessPair(*witness, *removal))
            .collect();
        out.list(&pairs);
        self.governance.encode(out);
        out.option(self.superseded_by.as_ref());
        out.list(&self.supersedes);
    }
}

impl Decode for ObjectRecord {
    fn decode(input: &mut Decoder<'_>) -> Result<ObjectRecord, DecodeError> {
        let object = ObjectId::decode(input)?;
        let size = ByteCount::decode(input)?;
        let derived_from = input.option()?;
        let foreign = input.list()?;
        let withdrawn = input.bool()?;
        let held = input.bool()?;
        let copies = input.ordered_list(|copy: &CopyRecord| copy.place)?;
        let approvals = input.ordered_list(|place: &PlaceId| *place)?;
        let pairs = input.ordered_list(|pair: &WitnessPair| *pair)?;
        let witnesses = pairs.into_iter().map(|pair| (pair.0, pair.1)).collect();
        let governance = Box::new(ObjectGovernance::decode(input)?);
        let superseded_by = input.option()?;
        let supersedes = input.ordered_list(|object: &ObjectId| *object)?;
        Ok(ObjectRecord {
            object,
            size,
            derived_from,
            foreign,
            withdrawn,
            held,
            copies,
            approvals,
            witnesses,
            governance,
            superseded_by,
            supersedes,
        })
    }
}
