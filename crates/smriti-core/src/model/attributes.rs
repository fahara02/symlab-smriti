//! What a person declares about places and devices besides where they sit in the tree: the kind
//! of medium a place keeps its copies on, whether it is kept offline, and which disks form one
//! device (a striped or mirrored set fails as one device, however many disks it has).
//!
//! These are journaled facts of their own, so a journal written before they existed reads back
//! with every place's medium unknown and no place offline. An unknown medium never counts as a
//! kind of its own.

use crate::base::ids::{DomainId, PlaceId};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::defaults::GROUP_DISKS_MAX;

/// The kind of medium a place keeps its copies on. Closed: a kind not listed is `Unknown`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaKind {
    /// Not declared. Never counts as a kind of its own.
    #[default]
    Unknown,
    /// A spinning hard disk.
    SpinningDisk,
    /// A solid-state disk or flash.
    SolidState,
    /// Magnetic tape.
    Tape,
    /// An optical disc.
    OpticalDisc,
    /// An object store reached over a network.
    ObjectStore,
    /// A removable disk, attached now and then.
    RemovableDisk,
}

impl MediaKind {
    /// Every kind, in tag order.
    pub const ALL: [MediaKind; 7] = [
        MediaKind::Unknown,
        MediaKind::SpinningDisk,
        MediaKind::SolidState,
        MediaKind::Tape,
        MediaKind::OpticalDisc,
        MediaKind::ObjectStore,
        MediaKind::RemovableDisk,
    ];

    /// True for a declared kind: one that may count as distinct.
    #[must_use]
    pub const fn is_known(self) -> bool {
        !matches!(self, MediaKind::Unknown)
    }

    /// The kind's tag in the encoding. A tag never changes meaning.
    const fn tag(self) -> u8 {
        match self {
            MediaKind::Unknown => 0,
            MediaKind::SpinningDisk => 1,
            MediaKind::SolidState => 2,
            MediaKind::Tape => 3,
            MediaKind::OpticalDisc => 4,
            MediaKind::ObjectStore => 5,
            MediaKind::RemovableDisk => 6,
        }
    }
}

/// The medium and the offline mark of a place, as a person declares them. A later declaration
/// for the same place replaces the earlier one; the journal keeps both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaceAttributes {
    /// The place.
    pub place: PlaceId,
    /// The kind of medium its copies are on.
    pub media: MediaKind,
    /// True for a place kept offline (unplugged, on a shelf): a copy there counts as the
    /// offline copy of the 3-2-1 picture.
    pub offline: bool,
}

impl PlaceAttributes {
    /// What a place has until a person says otherwise: an unknown medium, not offline.
    #[must_use]
    pub const fn unknown(place: PlaceId) -> PlaceAttributes {
        PlaceAttributes {
            place,
            media: MediaKind::Unknown,
            offline: false,
        }
    }
}

/// How the disks of one device share their bytes. Whatever it is, the device fails as one for
/// counting copies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arrangement {
    /// Bytes striped across the disks: one disk lost loses the device.
    Striped,
    /// Every disk holds the same bytes.
    Mirrored,
    /// Striped with parity over the disks.
    Parity,
    /// Disks joined end to end into one volume.
    Spanned,
}

impl Arrangement {
    /// The arrangement's tag in the encoding.
    const fn tag(self) -> u8 {
        match self {
            Arrangement::Striped => 0,
            Arrangement::Mirrored => 1,
            Arrangement::Parity => 2,
            Arrangement::Spanned => 3,
        }
    }
}

/// A person's declaration that several disks, each declared as a device, form one device:
/// copies on any of them count once, as copies on `device`. Disks join once and never leave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceGroup {
    /// The device the disks form, a declared device node that is not itself a disk of another.
    pub device: DomainId,
    /// How the disks share their bytes.
    pub arrangement: Arrangement,
    /// The disks, each a declared device node at the same site, in increasing order.
    pub disks: Vec<DomainId>,
}

/// One disk's place in a group, as the place table keeps it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Membership {
    /// The disk.
    pub disk: DomainId,
    /// The device it is part of.
    pub device: DomainId,
    /// How the device's disks share their bytes.
    pub arrangement: Arrangement,
}

impl Encode for MediaKind {
    fn encode(&self, out: &mut Encoder) {
        out.tag(self.tag());
    }
}

impl Decode for MediaKind {
    fn decode(input: &mut Decoder<'_>) -> Result<MediaKind, DecodeError> {
        let at = input.position();
        let found = input.tag()?;
        MediaKind::ALL
            .into_iter()
            .find(|kind| kind.tag() == found)
            .ok_or(DecodeError::BadTag { at })
    }
}

impl Encode for Arrangement {
    fn encode(&self, out: &mut Encoder) {
        out.tag(self.tag());
    }
}

impl Decode for Arrangement {
    fn decode(input: &mut Decoder<'_>) -> Result<Arrangement, DecodeError> {
        let at = input.position();
        let all = [
            Arrangement::Striped,
            Arrangement::Mirrored,
            Arrangement::Parity,
            Arrangement::Spanned,
        ];
        let found = input.tag()?;
        all.into_iter()
            .find(|arrangement| arrangement.tag() == found)
            .ok_or(DecodeError::BadTag { at })
    }
}

impl Encode for PlaceAttributes {
    fn encode(&self, out: &mut Encoder) {
        self.place.encode(out);
        self.media.encode(out);
        out.bool(self.offline);
    }
}

impl Decode for PlaceAttributes {
    fn decode(input: &mut Decoder<'_>) -> Result<PlaceAttributes, DecodeError> {
        Ok(PlaceAttributes {
            place: PlaceId::decode(input)?,
            media: MediaKind::decode(input)?,
            offline: input.bool()?,
        })
    }
}

impl Encode for DeviceGroup {
    fn encode(&self, out: &mut Encoder) {
        self.device.encode(out);
        self.arrangement.encode(out);
        out.list(&self.disks);
    }
}

impl Decode for DeviceGroup {
    fn decode(input: &mut Decoder<'_>) -> Result<DeviceGroup, DecodeError> {
        let device = DomainId::decode(input)?;
        let arrangement = Arrangement::decode(input)?;
        let at = input.position();
        let disks: Vec<DomainId> = input.ordered_list(|disk: &DomainId| *disk)?;
        if !group_size_fits(disks.len()) {
            return Err(DecodeError::BadNumber { at });
        }
        Ok(DeviceGroup {
            device,
            arrangement,
            disks,
        })
    }
}

/// True for a group of at least one disk and at most `GROUP_DISKS_MAX`.
#[must_use]
pub fn group_size_fits(disks: usize) -> bool {
    disks > 0 && u64::try_from(disks).is_ok_and(|disks| disks <= GROUP_DISKS_MAX)
}

impl Encode for Membership {
    fn encode(&self, out: &mut Encoder) {
        self.disk.encode(out);
        self.device.encode(out);
        self.arrangement.encode(out);
    }
}

impl Decode for Membership {
    fn decode(input: &mut Decoder<'_>) -> Result<Membership, DecodeError> {
        Ok(Membership {
            disk: DomainId::decode(input)?,
            device: DomainId::decode(input)?,
            arrangement: Arrangement::decode(input)?,
        })
    }
}
