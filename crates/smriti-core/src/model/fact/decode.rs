//! Reading a fact back from its canonical bytes.

use super::*;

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
