//! Each wish of the archive carried out against the places, the index and the pick-up place.
//! A wish to a place that is not attached is answered "unreachable"; a wish with no answer
//! (forget, read the journals) gives none.

use std::io::Read;

use smriti_core::{
    DurationMs, ObjectId, PlaceId, Source, Wish, WishAnswer, WishFailure, WishId, WishKind,
};
use smriti_layout::native::{self, ObjectState, manifest::ObjectManifest};
use smriti_store::Place;

use crate::copies;
use crate::engine::{Engine, Staged};
use crate::ids::layout_object;
use crate::index::{ScanRequest, ScanRule};
use crate::journal;
use crate::pickup::manifest_from_record;

/// The answer to a wish the engine cannot carry out where it was sent.
const CANNOT: WishAnswer = WishAnswer::Failed(WishFailure::Io);
/// The answer to a wish for a place that is not attached.
const UNREACHABLE: WishAnswer = WishAnswer::Failed(WishFailure::Unreachable);

impl Engine {
    /// Carries out one wish; none for a wish that has no answer.
    pub(crate) fn carry_out(&mut self, wish: &Wish) -> Option<WishAnswer> {
        let answer = match &wish.kind {
            WishKind::ReadJournals | WishKind::Forget { .. } => return None,
            // No sync edge is attached to the engine yet: a comparison or a pull fails.
            WishKind::Compare { .. } | WishKind::Pull { .. } => CANNOT,
            WishKind::Scan {
                order,
                after,
                limit,
                as_of,
                at_places,
            } => self.scan(&ScanRequest {
                order: *order,
                after: *after,
                limit: *limit,
                as_of: *as_of,
                at_places,
            }),
            WishKind::Fetch { object } => match self.core.index.record(*object) {
                Ok(record) => WishAnswer::Fetched(record),
                Err(_bug) => CANNOT,
            },
            WishKind::WriteTemp { .. }
            | WishKind::SyncFile { .. }
            | WishKind::Publish { .. }
            | WishKind::SyncFolder { .. }
            | WishKind::ReadBack { .. }
            | WishKind::Check { .. }
            | WishKind::SetAside { .. }
            | WishKind::Hold { .. }
            | WishKind::Remove { .. }
            | WishKind::AppendJournal { .. }
            | WishKind::ShipJournal { .. }
            | WishKind::CleanTemps { .. } => self.at_place(wish),
        };
        self.volumes.note_answer(&wish.kind, &answer);
        Some(answer)
    }

    /// Answers a scan from the index with the core's own rules, judged by the places attached
    /// now: the scan the core asks for at opening, before any place is attached, still finds
    /// the work at the places attached since.
    fn scan(&self, request: &ScanRequest<'_>) -> WishAnswer {
        let values = self.settings.values();
        let rule = ScanRule {
            level: values.count_level,
            target: values.copies_target,
            lead: DurationMs(values.check_lead_ms),
        };
        let attached: Vec<PlaceId> = self
            .spots
            .iter()
            .filter(|spot| spot.attached)
            .map(|spot| spot.spec.id)
            .collect();
        let request = ScanRequest {
            at_places: &attached,
            ..*request
        };
        self.core.index.scan(rule, &request).unwrap_or(CANNOT)
    }

    /// The position of `place` among the places, if it is attached.
    fn reachable(&self, place: PlaceId) -> Option<usize> {
        self.spots
            .iter()
            .position(|spot| spot.spec.id == place && spot.attached)
    }

    /// Carries out a wish at its place: the steps of a write that the engine stages first,
    /// shipping the journal, and the rest at the folder.
    fn at_place(&mut self, wish: &Wish) -> WishAnswer {
        let Some(position) = wish.kind.place().and_then(|place| self.reachable(place)) else {
            return UNREACHABLE;
        };
        match &wish.kind {
            WishKind::WriteTemp { object, source, .. } => self.stage(wish.id, *object, *source),
            WishKind::SyncFile { temp, .. } => {
                if self.core.staged.contains_key(temp) {
                    WishAnswer::Done
                } else {
                    CANNOT
                }
            }
            WishKind::Publish { temp, .. } => self.publish(position, *temp),
            WishKind::ShipJournal { through, .. } => self.ship(position, through.0),
            WishKind::SyncFolder { .. }
            | WishKind::ReadBack { .. }
            | WishKind::Check { .. }
            | WishKind::SetAside { .. }
            | WishKind::Hold { .. }
            | WishKind::Remove { .. }
            | WishKind::AppendJournal { .. }
            | WishKind::CleanTemps { .. }
            | WishKind::ReadJournals
            | WishKind::Scan { .. }
            | WishKind::Fetch { .. }
            | WishKind::Forget { .. }
            | WishKind::Compare { .. }
            | WishKind::Pull { .. } => self.at_folder(position, wish.id, &wish.kind),
        }
    }

    /// Carries out a wish that one folder place does alone.
    fn at_folder(&self, position: usize, wish: WishId, kind: &WishKind) -> WishAnswer {
        let Some(spot) = self.spots.get(position) else {
            return UNREACHABLE;
        };
        let Some(folder) = spot.place() else {
            return UNREACHABLE;
        };
        match kind {
            WishKind::SyncFolder { object, .. } => copies::named(folder, *object),
            WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                copies::hash(folder, *object)
            }
            WishKind::SetAside { object, .. } => {
                self.prepare_keys(*object);
                copies::set_aside(folder, *object, wish)
            }
            WishKind::Hold {
                object, duration, ..
            } if spot.spec.can_hold => {
                copies::hold(folder, *object, *duration, u64::from(self.epoch.0))
            }
            WishKind::Hold { .. } => WishAnswer::Failed(WishFailure::Refused),
            WishKind::Remove { object, .. } if self.removal_held(*object) => {
                WishAnswer::Failed(WishFailure::Refused)
            }
            WishKind::Remove {
                object, not_after, ..
            } => copies::remove(folder, *object, self.core.remaining(*not_after)),
            WishKind::AppendJournal { bytes, .. } => journal::append(folder, bytes),
            WishKind::CleanTemps { .. } => spot.store.clean(),
            WishKind::WriteTemp { .. }
            | WishKind::SyncFile { .. }
            | WishKind::Publish { .. }
            | WishKind::ShipJournal { .. }
            | WishKind::ReadJournals
            | WishKind::Scan { .. }
            | WishKind::Fetch { .. }
            | WishKind::Forget { .. }
            | WishKind::Compare { .. }
            | WishKind::Pull { .. } => CANNOT,
        }
    }

    /// Begins a write: notes where the bytes come from and the manifest the copy will carry.
    /// The bytes are written, flushed and named in one recipe when the archive asks to publish.
    fn stage(&mut self, wish: WishId, object: ObjectId, source: Source) -> WishAnswer {
        let manifest = match source {
            Source::Incoming => self.core.pickup.manifest(object).cloned(),
            Source::Place(from) => self.manifest_at(from, object),
        };
        let Some(manifest) = manifest else {
            return CANNOT;
        };
        let staged = Staged {
            object,
            source,
            manifest,
        };
        let _earlier = self.core.staged.insert(wish, staged);
        WishAnswer::Done
    }

    /// The manifest of the copy at `from`; made from the index if it cannot be read there.
    fn manifest_at(&self, from: PlaceId, object: ObjectId) -> Option<ObjectManifest> {
        if self.volumes.doubts(from, object) {
            return None;
        }
        let spot = self.spots.get(self.reachable(from)?)?;
        match native::read_object(spot.place()?, &layout_object(object)) {
            Ok(ObjectState::Committed(manifest)) => Some(manifest),
            Ok(ObjectState::Unfinished | ObjectState::Absent) | Err(_) => {
                let record = self.core.index.record(object).ok()??;
                Some(manifest_from_record(&record))
            }
        }
    }

    /// Writes a staged copy at the place at `position` by the place's whole recipe.
    fn publish(&mut self, position: usize, temp: WishId) -> WishAnswer {
        let Some(staged) = self.core.staged.remove(&temp) else {
            return CANNOT;
        };
        let Some(mut source) = self.open_source(staged.source, staged.object) else {
            return CANNOT;
        };
        let Some(spot) = self.spots.get(position) else {
            return UNREACHABLE;
        };
        if spot.store.is_sealed() {
            self.prepare_keys(staged.object);
        }
        let Some(place) = spot.place() else {
            return UNREACHABLE;
        };
        let mut sealed = None;
        let answer = copies::publish(place, &staged.manifest, &mut source, &mut sealed);
        if let Some(digest) = sealed {
            // The digest is a record for checks without keys; the copy stands either way.
            let _recorded = self
                .keys
                .record_copy(&staged.object.0, &spot.spec.id.0, &digest);
            self.shelve(smriti_store::Owner::Object(staged.object.0));
        }
        answer
    }

    /// Opens the bytes a write copies: the offered file, or the copy at another place.
    fn open_source(&self, source: Source, object: ObjectId) -> Option<Box<dyn Read>> {
        match source {
            Source::Incoming => self.core.pickup.open(object),
            Source::Place(from) => {
                // A copy the volume check doubts is never the source of another copy.
                if self.volumes.doubts(from, object) {
                    return None;
                }
                let spot = self.spots.get(self.reachable(from)?)?;
                let key = native::content_key(&layout_object(object)).ok()?;
                let reader: Box<dyn Read> = spot.place()?.get(&key).ok()?;
                Some(reader)
            }
        }
    }

    /// Brings the journal at `position` up to `through` from the other attached places.
    fn ship(&self, position: usize, through: u64) -> WishAnswer {
        let Some(target) = self.spots.get(position).and_then(|spot| spot.place()) else {
            return UNREACHABLE;
        };
        let sources: Vec<&dyn Place> = self
            .spots
            .iter()
            .enumerate()
            .filter(|(other, spot)| *other != position && spot.attached)
            .filter_map(|(_, spot)| spot.place())
            .collect();
        journal::ship(&sources, target, through)
    }
}
