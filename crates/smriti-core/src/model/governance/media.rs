//! What the policy reads of a place's medium: its kind and whether it is offline, through
//! `PlaceMedia`. The media are described by the attributes (`PlaceAttributes`,
//! `PlaceTable::attributes`); `DeclaredMedia` reads them from the place table.

use crate::base::ids::PlaceId;
pub use crate::model::attributes::MediaKind;
use crate::model::places::PlaceTable;

/// Where governance reads the medium of a place and whether it is offline.
pub trait PlaceMedia {
    /// The medium of `place`; `Unknown` when not described.
    fn media(&self, place: PlaceId) -> MediaKind;
    /// True when `place` is offline.
    fn offline(&self, place: PlaceId) -> bool;
}

/// The media as the place table says them: the attributes a person described, and offline
/// also for a place declared offline-only.
#[derive(Clone, Copy, Debug)]
pub struct DeclaredMedia<'a>(pub &'a PlaceTable);

impl PlaceMedia for DeclaredMedia<'_> {
    fn media(&self, place: PlaceId) -> MediaKind {
        self.0.attributes(place).media
    }

    fn offline(&self, place: PlaceId) -> bool {
        let declared = self.0.place(place).is_some_and(|place| place.offline_only);
        declared || self.0.attributes(place).offline
    }
}
