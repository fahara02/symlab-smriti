//! Facts: what the journal records. Decisions (accepted, linked, withdrawn, held, released,
//! approved, removed), the places and domains a person declared, and what the archive saw of its
//! copies (stored, checked, set aside). The index is nothing but these facts folded in order, so
//! the files alone are enough to rebuild it (guarantee 6).

use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::{ByteCount, TimeMs};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::attributes::{DeviceGroup, PlaceAttributes};
use crate::model::correction::Correction;
use crate::model::defaults::{
    FOREIGN_DIGESTS_MAX, FOREIGN_METHOD_BYTES_MAX, FOREIGN_VALUE_BYTES_MAX,
};
use crate::model::domain::{DomainDeclaration, PlaceDeclaration};
use crate::model::governance::fact::GovernanceFact;
use crate::model::label::LabelChange;

/// A hash a sender computed by its own method, such as over the data part only. Kept by name,
/// checked by the adapter, never used as the identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ForeignDigest {
    /// The method's name, such as `"sender-data-sha256"`.
    pub method: String,
    /// The digest's bytes.
    pub value: Vec<u8>,
}

/// What a read and hash of a copy found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CheckOutcome {
    /// The bytes hash to the object's id.
    Intact,
    /// The bytes are there and hash to something else.
    Damaged,
    /// The place answered and has no such file.
    Missing,
}

/// One fact of the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fact {
    /// A person declared a node of the domain tree.
    DomainDeclared(DomainDeclaration),
    /// A person declared a place.
    PlaceDeclared(PlaceDeclaration),
    /// An object was accepted: its first copy is durable.
    Accepted {
        /// The object.
        object: ObjectId,
        /// Its size.
        size: ByteCount,
        /// The object it was derived from, if any.
        derived_from: Option<ObjectId>,
        /// Hashes by other methods, kept by name.
        foreign: Vec<ForeignDigest>,
    },
    /// A copy was written by the safe-write recipe and read back whole.
    Stored {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
        /// When the read-back began.
        at: TimeMs,
    },
    /// A copy was read and hashed.
    Checked {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
        /// What the check found.
        outcome: CheckOutcome,
        /// When the check began: a later fact about the copy wins only if it began later.
        at: TimeMs,
    },
    /// A damaged copy's file was moved aside, kept, so the place can be written again.
    SetAside {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
    /// A person corrected the object an object was derived from.
    Linked {
        /// The object.
        object: ObjectId,
        /// Its origin, or none.
        derived_from: Option<ObjectId>,
    },
    /// A person withdrew an object: hidden from views, never removed by this fact.
    Withdrawn {
        /// The object.
        object: ObjectId,
    },
    /// A person put an object on hold: none of its copies is removed while it holds.
    Held {
        /// The object.
        object: ObjectId,
    },
    /// A person released a hold.
    Released {
        /// The object.
        object: ObjectId,
    },
    /// A person approved the removal of one copy.
    RemovalApproved {
        /// The object.
        object: ObjectId,
        /// The place to remove it from.
        place: PlaceId,
    },
    /// A place that cannot hold was checked fresh as a witness of a removal, and is not removed
    /// while that removal is open.
    Witnessed {
        /// The object.
        object: ObjectId,
        /// The witness place.
        witness: PlaceId,
        /// The place the copy is removed from.
        removal: PlaceId,
    },
    /// A copy was removed by an approved decision. The tombstone is permanent.
    Removed {
        /// The object.
        object: ObjectId,
        /// The place.
        place: PlaceId,
    },
    /// Placement policy, holds, retention, removal authorizations and certificates.
    Governance(Box<GovernanceFact>),
    /// A person said that one object supersedes another: the retired one is hidden from
    /// views and kept; the link is kept both ways.
    Corrected(Correction),
    /// A person revoked the correction that stands for the retired object: it is current
    /// again, and a new correction of it may be made. The link is kept in the journal.
    CorrectionRevoked(Correction),
    /// A person declared a place's medium and offline mark; it replaces an earlier one.
    PlaceDescribed(PlaceAttributes),
    /// A person declared that several disks form one device.
    DevicesGrouped(DeviceGroup),
    /// A person or a sender changed an object's labels.
    Labelled(LabelChange),
}

impl Fact {
    /// The object the fact is about; none for declarations.
    #[must_use]
    pub fn object(&self) -> Option<ObjectId> {
        match self {
            Fact::DomainDeclared(_)
            | Fact::PlaceDeclared(_)
            | Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_) => None,
            Fact::Labelled(change) => Some(change.object),
            Fact::Accepted { object, .. }
            | Fact::Stored { object, .. }
            | Fact::Checked { object, .. }
            | Fact::SetAside { object, .. }
            | Fact::Linked { object, .. }
            | Fact::Withdrawn { object }
            | Fact::Held { object }
            | Fact::Released { object }
            | Fact::RemovalApproved { object, .. }
            | Fact::Witnessed { object, .. }
            | Fact::Removed { object, .. } => Some(*object),
            Fact::Governance(fact) => fact.object(),
            Fact::Corrected(correction) | Fact::CorrectionRevoked(correction) => {
                Some(correction.retired)
            }
        }
    }

    /// The second object a fact is about, if it has one: the successor of a correction.
    #[must_use]
    pub fn also_about(&self) -> Option<ObjectId> {
        match self {
            Fact::Corrected(correction) | Fact::CorrectionRevoked(correction) => {
                Some(correction.by)
            }
            Fact::DomainDeclared(_)
            | Fact::PlaceDeclared(_)
            | Fact::Accepted { .. }
            | Fact::Stored { .. }
            | Fact::Checked { .. }
            | Fact::SetAside { .. }
            | Fact::Linked { .. }
            | Fact::Withdrawn { .. }
            | Fact::Held { .. }
            | Fact::Released { .. }
            | Fact::RemovalApproved { .. }
            | Fact::Witnessed { .. }
            | Fact::Removed { .. }
            | Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_)
            | Fact::Labelled(_)
            | Fact::Governance(_) => None,
        }
    }

    /// True when the fact is about `object`, as its first or its second object.
    #[must_use]
    pub fn concerns(&self, object: ObjectId) -> bool {
        self.object() == Some(object) || self.also_about() == Some(object)
    }
}

impl Encode for ForeignDigest {
    fn encode(&self, out: &mut Encoder) {
        out.text(&self.method);
        out.blob(&self.value);
    }
}

impl Decode for ForeignDigest {
    fn decode(input: &mut Decoder<'_>) -> Result<ForeignDigest, DecodeError> {
        let at = input.position();
        let method = input.text()?;
        let value = input.blob()?;
        let fits = within(method.len(), FOREIGN_METHOD_BYTES_MAX)
            && within(value.len(), FOREIGN_VALUE_BYTES_MAX);
        if !fits {
            return Err(DecodeError::BadNumber { at });
        }
        Ok(ForeignDigest { method, value })
    }
}

/// True when `length` is at most `limit`.
fn within(length: usize, limit: u64) -> bool {
    u64::try_from(length).is_ok_and(|length| length <= limit)
}

/// True when a list of foreign digests keeps its limits.
#[must_use]
pub fn foreign_fits(foreign: &[ForeignDigest]) -> bool {
    within(foreign.len(), FOREIGN_DIGESTS_MAX)
        && foreign.iter().all(|digest| {
            within(digest.method.len(), FOREIGN_METHOD_BYTES_MAX)
                && within(digest.value.len(), FOREIGN_VALUE_BYTES_MAX)
        })
}

impl Encode for CheckOutcome {
    fn encode(&self, out: &mut Encoder) {
        out.tag(match self {
            CheckOutcome::Intact => 0,
            CheckOutcome::Damaged => 1,
            CheckOutcome::Missing => 2,
        });
    }
}

impl Decode for CheckOutcome {
    fn decode(input: &mut Decoder<'_>) -> Result<CheckOutcome, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(CheckOutcome::Intact),
            1 => Ok(CheckOutcome::Damaged),
            2 => Ok(CheckOutcome::Missing),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

/// Tags of the facts. A tag never changes meaning.
mod tag {
    pub const DOMAIN: u8 = 0;
    pub const PLACE: u8 = 1;
    pub const ACCEPTED: u8 = 2;
    pub const STORED: u8 = 3;
    pub const CHECKED: u8 = 4;
    pub const SET_ASIDE: u8 = 5;
    pub const LINKED: u8 = 6;
    pub const WITHDRAWN: u8 = 7;
    pub const HELD: u8 = 8;
    pub const RELEASED: u8 = 9;
    pub const APPROVED: u8 = 10;
    pub const WITNESSED: u8 = 11;
    pub const REMOVED: u8 = 12;
    /// From the range 23..=29 set aside for governance, so parallel work keeps its own tags.
    pub const GOVERNANCE: u8 = 23;
    /// In 30..=36, the range set aside for corrections, so parallel additions do not meet it.
    pub const CORRECTED: u8 = 30;
    /// The revocation of a correction, from the same range.
    pub const CORRECTION_REVOKED: u8 = 31;
    pub const DESCRIBED: u8 = 20;
    pub const GROUPED: u8 = 21;
    pub const LABELLED: u8 = 22;
}

impl Encode for Fact {
    fn encode(&self, out: &mut Encoder) {
        match self {
            Fact::DomainDeclared(declaration) => {
                out.tag(tag::DOMAIN);
                declaration.encode(out);
            }
            Fact::PlaceDeclared(declaration) => {
                out.tag(tag::PLACE);
                declaration.encode(out);
            }
            Fact::Accepted {
                object,
                size,
                derived_from,
                foreign,
            } => {
                out.tag(tag::ACCEPTED);
                object.encode(out);
                size.encode(out);
                out.option(derived_from.as_ref());
                out.list(foreign);
            }
            Fact::Stored { .. } | Fact::Checked { .. } | Fact::SetAside { .. } => {
                encode_copy_fact(self, out);
            }
            Fact::Linked { .. }
            | Fact::Withdrawn { .. }
            | Fact::Held { .. }
            | Fact::Released { .. }
            | Fact::RemovalApproved { .. }
            | Fact::Witnessed { .. }
            | Fact::Removed { .. } => encode_decision(self, out),
            Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_)
            | Fact::Labelled(_)
            | Fact::Governance(_)
            | Fact::Corrected(_)
            | Fact::CorrectionRevoked(_) => encode_addition(self, out),
        }
    }
}

/// Writes a fact added after the first facts: a place's medium, a group of disks, labels,
/// governance, a correction.
fn encode_addition(fact: &Fact, out: &mut Encoder) {
    match fact {
        Fact::PlaceDescribed(attributes) => {
            out.tag(tag::DESCRIBED);
            attributes.encode(out);
        }
        Fact::DevicesGrouped(group) => {
            out.tag(tag::GROUPED);
            group.encode(out);
        }
        Fact::Labelled(change) => {
            out.tag(tag::LABELLED);
            change.encode(out);
        }
        Fact::Governance(fact) => {
            out.tag(tag::GOVERNANCE);
            fact.encode(out);
        }
        Fact::Corrected(correction) => {
            out.tag(tag::CORRECTED);
            correction.encode(out);
        }
        Fact::CorrectionRevoked(correction) => {
            out.tag(tag::CORRECTION_REVOKED);
            correction.encode(out);
        }
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::Accepted { .. }
        | Fact::Stored { .. }
        | Fact::Checked { .. }
        | Fact::SetAside { .. }
        | Fact::Linked { .. }
        | Fact::Withdrawn { .. }
        | Fact::Held { .. }
        | Fact::Released { .. }
        | Fact::RemovalApproved { .. }
        | Fact::Witnessed { .. }
        | Fact::Removed { .. } => {}
    }
}

/// Writes a fact about what the archive saw of a copy.
fn encode_copy_fact(fact: &Fact, out: &mut Encoder) {
    match fact {
        Fact::Stored { object, place, at } => {
            out.tag(tag::STORED);
            object.encode(out);
            place.encode(out);
            at.encode(out);
        }
        Fact::Checked {
            object,
            place,
            outcome,
            at,
        } => {
            out.tag(tag::CHECKED);
            object.encode(out);
            place.encode(out);
            outcome.encode(out);
            at.encode(out);
        }
        Fact::SetAside { object, place } => object_place(out, tag::SET_ASIDE, *object, *place),
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::Accepted { .. }
        | Fact::Linked { .. }
        | Fact::Withdrawn { .. }
        | Fact::Held { .. }
        | Fact::Released { .. }
        | Fact::RemovalApproved { .. }
        | Fact::Witnessed { .. }
        | Fact::Removed { .. }
        | Fact::Governance(_)
        | Fact::Corrected(_)
        | Fact::CorrectionRevoked(_)
        | Fact::PlaceDescribed(_)
        | Fact::DevicesGrouped(_)
        | Fact::Labelled(_) => {}
    }
}

/// Writes a person's decision or a removal.
fn encode_decision(fact: &Fact, out: &mut Encoder) {
    match fact {
        Fact::Linked {
            object,
            derived_from,
        } => {
            out.tag(tag::LINKED);
            object.encode(out);
            out.option(derived_from.as_ref());
        }
        Fact::Withdrawn { object } => object_only(out, tag::WITHDRAWN, *object),
        Fact::Held { object } => object_only(out, tag::HELD, *object),
        Fact::Released { object } => object_only(out, tag::RELEASED, *object),
        Fact::RemovalApproved { object, place } => {
            object_place(out, tag::APPROVED, *object, *place)
        }
        Fact::Witnessed {
            object,
            witness,
            removal,
        } => {
            object_place(out, tag::WITNESSED, *object, *witness);
            removal.encode(out);
        }
        Fact::Removed { object, place } => object_place(out, tag::REMOVED, *object, *place),
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::Accepted { .. }
        | Fact::Stored { .. }
        | Fact::Checked { .. }
        | Fact::SetAside { .. }
        | Fact::Governance(_)
        | Fact::Corrected(_)
        | Fact::CorrectionRevoked(_)
        | Fact::PlaceDescribed(_)
        | Fact::DevicesGrouped(_)
        | Fact::Labelled(_) => {}
    }
}

/// Writes a tag and an object.
fn object_only(out: &mut Encoder, tag: u8, object: ObjectId) {
    out.tag(tag);
    object.encode(out);
}

/// Writes a tag, an object and a place.
fn object_place(out: &mut Encoder, tag: u8, object: ObjectId, place: PlaceId) {
    object_only(out, tag, object);
    place.encode(out);
}

impl Decode for Fact {
    fn decode(input: &mut Decoder<'_>) -> Result<Fact, DecodeError> {
        let at = input.position();
        let found = input.tag()?;
        match found {
            tag::DOMAIN => DomainDeclaration::decode(input).map(Fact::DomainDeclared),
            tag::PLACE => PlaceDeclaration::decode(input).map(Fact::PlaceDeclared),
            tag::ACCEPTED => decode_accepted(input),
            tag::STORED | tag::CHECKED | tag::SET_ASIDE => decode_copy_fact(found, input),
            tag::LINKED..=tag::REMOVED => decode_decision(found, input),
            tag::GOVERNANCE => {
                GovernanceFact::decode(input).map(|fact| Fact::Governance(Box::new(fact)))
            }
            tag::CORRECTED => Correction::decode(input).map(Fact::Corrected),
            tag::CORRECTION_REVOKED => Correction::decode(input).map(Fact::CorrectionRevoked),
            tag::DESCRIBED => PlaceAttributes::decode(input).map(Fact::PlaceDescribed),
            tag::GROUPED => DeviceGroup::decode(input).map(Fact::DevicesGrouped),
            tag::LABELLED => LabelChange::decode(input).map(Fact::Labelled),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

/// Reads the rest of an `Accepted` fact.
fn decode_accepted(input: &mut Decoder<'_>) -> Result<Fact, DecodeError> {
    let object = ObjectId::decode(input)?;
    let size = ByteCount::decode(input)?;
    let derived_from = input.option()?;
    let at = input.position();
    let foreign: Vec<ForeignDigest> = input.list()?;
    if !within(foreign.len(), FOREIGN_DIGESTS_MAX) {
        return Err(DecodeError::BadNumber { at });
    }
    Ok(Fact::Accepted {
        object,
        size,
        derived_from,
        foreign,
    })
}

/// Reads the rest of a fact about a copy, whose tag was `found`.
fn decode_copy_fact(found: u8, input: &mut Decoder<'_>) -> Result<Fact, DecodeError> {
    let object = ObjectId::decode(input)?;
    let place = PlaceId::decode(input)?;
    if found == tag::SET_ASIDE {
        return Ok(Fact::SetAside { object, place });
    }
    if found == tag::STORED {
        let at = TimeMs::decode(input)?;
        return Ok(Fact::Stored { object, place, at });
    }
    let outcome = CheckOutcome::decode(input)?;
    let at = TimeMs::decode(input)?;
    Ok(Fact::Checked {
        object,
        place,
        outcome,
        at,
    })
}

/// Reads the rest of a decision, whose tag was `found`.
fn decode_decision(found: u8, input: &mut Decoder<'_>) -> Result<Fact, DecodeError> {
    let object = ObjectId::decode(input)?;
    match found {
        tag::LINKED => Ok(Fact::Linked {
            object,
            derived_from: input.option()?,
        }),
        tag::WITHDRAWN => Ok(Fact::Withdrawn { object }),
        tag::HELD => Ok(Fact::Held { object }),
        tag::RELEASED => Ok(Fact::Released { object }),
        _ => decode_place_decision(found, object, input),
    }
}

/// Reads the rest of a decision about one copy, whose tag was `found`.
fn decode_place_decision(
    found: u8,
    object: ObjectId,
    input: &mut Decoder<'_>,
) -> Result<Fact, DecodeError> {
    let place = PlaceId::decode(input)?;
    match found {
        tag::APPROVED => Ok(Fact::RemovalApproved { object, place }),
        tag::WITNESSED => Ok(Fact::Witnessed {
            object,
            witness: place,
            removal: PlaceId::decode(input)?,
        }),
        _ => Ok(Fact::Removed { object, place }),
    }
}
