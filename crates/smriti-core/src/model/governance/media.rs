//! What the policy reads of a place's medium: its kind and whether it is offline. Media are
//! described by the attributes work (`PlaceAttributes`, `PlaceTable::attributes`); governance
//! reads them only through `PlaceMedia`, so the merge wires that trait to the attributes.
//!
//! `MediaKind` is a copy of the attributes' enum, the same names in the same order, so the merge
//! drops this copy and keeps theirs.

use crate::base::ids::PlaceId;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::places::PlaceTable;

/// The kind of medium a place is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaKind {
    /// Not described: counts as no medium of its own.
    #[default]
    Unknown,
    /// Spinning disks.
    SpinningDisk,
    /// Solid-state storage.
    SolidState,
    /// Tape.
    Tape,
    /// Optical discs.
    OpticalDisc,
    /// An object store.
    ObjectStore,
    /// A removable disk.
    RemovableDisk,
}

/// Where governance reads the medium of a place and whether it is offline.
pub trait PlaceMedia {
    /// The medium of `place`; `Unknown` when not described.
    fn media(&self, place: PlaceId) -> MediaKind;
    /// True when `place` is offline (mostly away).
    fn offline(&self, place: PlaceId) -> bool;
}

/// The media as the place declarations alone say: every medium unknown, offline when a place
/// was declared offline-only. Used until the attributes describe the places.
#[derive(Clone, Copy, Debug)]
pub struct DeclaredMedia<'a>(pub &'a PlaceTable);

impl PlaceMedia for DeclaredMedia<'_> {
    fn media(&self, _place: PlaceId) -> MediaKind {
        MediaKind::Unknown
    }

    fn offline(&self, place: PlaceId) -> bool {
        self.0.place(place).is_some_and(|place| place.offline_only)
    }
}

impl Encode for MediaKind {
    fn encode(&self, out: &mut Encoder) {
        out.tag(match self {
            MediaKind::Unknown => 0,
            MediaKind::SpinningDisk => 1,
            MediaKind::SolidState => 2,
            MediaKind::Tape => 3,
            MediaKind::OpticalDisc => 4,
            MediaKind::ObjectStore => 5,
            MediaKind::RemovableDisk => 6,
        });
    }
}

impl Decode for MediaKind {
    fn decode(input: &mut Decoder<'_>) -> Result<MediaKind, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(MediaKind::Unknown),
            1 => Ok(MediaKind::SpinningDisk),
            2 => Ok(MediaKind::SolidState),
            3 => Ok(MediaKind::Tape),
            4 => Ok(MediaKind::OpticalDisc),
            5 => Ok(MediaKind::ObjectStore),
            6 => Ok(MediaKind::RemovableDisk),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}
