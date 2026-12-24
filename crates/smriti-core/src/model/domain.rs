//! The declared domain tree: what fails together, as a person says it. Sites hold devices,
//! devices hold volumes, and a place sits at one volume. Unknown redundancy is none: a place
//! whose path is not declared counts for nothing.

use crate::base::ids::{DomainId, PlaceId};
use crate::base::units::{DurationMs, PartsPerBillion};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};

/// The kind of a node, from the top of the tree down.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DomainLevel {
    /// A site: a building, a town. A fire takes all of it.
    Site,
    /// A device: a disk, a box, a striped array (one device however many disks it has).
    Device,
    /// A volume on a device: a partition, a folder tree, a bucket.
    Volume,
}

/// A node of the tree as a person declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DomainDeclaration {
    /// The node's number.
    pub node: DomainId,
    /// Its level.
    pub level: DomainLevel,
    /// The node above it: none for a site, a site for a device, a device for a volume.
    pub parent: Option<DomainId>,
    /// The chance a year that the whole node is lost, for the loss-risk display only.
    pub shock_ppb_year: PartsPerBillion,
}

/// A place as a person declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceDeclaration {
    /// The UUID written on the place.
    pub place: PlaceId,
    /// The volume node it sits at.
    pub volume: DomainId,
    /// True when the place can hold a copy for a duration it measures itself.
    pub can_hold: bool,
    /// True for a place that is mostly away, such as a disk in a drawer: nothing is removed
    /// from it automatically.
    pub offline_only: bool,
    /// How long a check of a copy here counts.
    pub check_age_max: DurationMs,
    /// The chance a year that the place is lost, for the loss-risk display only.
    pub failure_ppb_year: PartsPerBillion,
    /// The chance a year that one copy here is damaged unseen, for the display only.
    pub damage_ppb_year: PartsPerBillion,
}

impl Encode for DomainLevel {
    fn encode(&self, out: &mut Encoder) {
        out.tag(match self {
            DomainLevel::Site => 0,
            DomainLevel::Device => 1,
            DomainLevel::Volume => 2,
        });
    }
}

impl Decode for DomainLevel {
    fn decode(input: &mut Decoder<'_>) -> Result<DomainLevel, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(DomainLevel::Site),
            1 => Ok(DomainLevel::Device),
            2 => Ok(DomainLevel::Volume),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

impl Encode for DomainDeclaration {
    fn encode(&self, out: &mut Encoder) {
        self.node.encode(out);
        self.level.encode(out);
        out.option(self.parent.as_ref());
        self.shock_ppb_year.encode(out);
    }
}

impl Decode for DomainDeclaration {
    fn decode(input: &mut Decoder<'_>) -> Result<DomainDeclaration, DecodeError> {
        Ok(DomainDeclaration {
            node: DomainId::decode(input)?,
            level: DomainLevel::decode(input)?,
            parent: input.option()?,
            shock_ppb_year: PartsPerBillion::decode(input)?,
        })
    }
}

impl Encode for PlaceDeclaration {
    fn encode(&self, out: &mut Encoder) {
        self.place.encode(out);
        self.volume.encode(out);
        out.bool(self.can_hold);
        out.bool(self.offline_only);
        self.check_age_max.encode(out);
        self.failure_ppb_year.encode(out);
        self.damage_ppb_year.encode(out);
    }
}

impl Decode for PlaceDeclaration {
    fn decode(input: &mut Decoder<'_>) -> Result<PlaceDeclaration, DecodeError> {
        Ok(PlaceDeclaration {
            place: PlaceId::decode(input)?,
            volume: DomainId::decode(input)?,
            can_hold: input.bool()?,
            offline_only: input.bool()?,
            check_age_max: DurationMs::decode(input)?,
            failure_ppb_year: PartsPerBillion::decode(input)?,
            damage_ppb_year: PartsPerBillion::decode(input)?,
        })
    }
}
