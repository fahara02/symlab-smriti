//! The edge: each wish carried out against the places and the index, as the simulator's edge
//! does (crates/smriti-core/tests/support/edge.rs), with the faults the visitor set on each
//! place's medium. The archive never sees these files; it sees only these answers.

use smriti_core::*;

use crate::support::setup::garbage;
use crate::support::store::{File, Temp};
use crate::world::{World, header_key, keepsake_of};

impl World {
    /// Carries out a wish; none for a wish with no answer.
    pub fn carry_out(&mut self, wish: &Wish) -> Option<WishAnswer> {
        let answer = match &wish.kind {
            WishKind::ReadJournals | WishKind::Forget { .. } => return None,
            WishKind::Scan {
                order,
                after,
                limit,
                as_of,
                at_places,
            } => self
                .index
                .scan(&self.draft, (*order, *after, *limit, *as_of), at_places),
            WishKind::Fetch { object } => {
                WishAnswer::Fetched(self.index.objects.get(object).cloned())
            }
            kind => {
                let index = kind.place().and_then(|place| self.store_index(place))?;
                if !self
                    .stores
                    .get(index)
                    .is_some_and(|store| store.reachable())
                {
                    return Some(WishAnswer::Failed(WishFailure::Unreachable));
                }
                self.at_place(index, wish)
            }
        };
        Some(answer)
    }

    fn at_place(&mut self, index: usize, wish: &Wish) -> WishAnswer {
        match &wish.kind {
            WishKind::WriteTemp { object, source, .. } => {
                self.write_temp(index, wish.id, (*object, *source))
            }
            WishKind::SyncFile { temp, .. } => self.sync_file(index, *temp),
            WishKind::Publish { temp, object, .. } => self.publish(index, *temp, *object),
            WishKind::SyncFolder { object, .. } => self.sync_folder(index, *object),
            WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                self.read(index, *object)
            }
            WishKind::SetAside { object, .. } => {
                if let Some(store) = self.stores.get_mut(index)
                    && let Some(file) = store.files.remove(object)
                {
                    store.aside.push((*object, file.content));
                }
                WishAnswer::Done
            }
            WishKind::Hold {
                object, duration, ..
            } => self.hold(index, *object, *duration),
            WishKind::Remove {
                object, not_after, ..
            } => self.remove(index, *object, *not_after),
            WishKind::AppendJournal { bytes, .. } => {
                let Some(key) = header_key(bytes) else {
                    return WishAnswer::Failed(WishFailure::Io);
                };
                match self.stores.get_mut(index) {
                    Some(store) => {
                        let durable = !store.medium.lies_about_flush;
                        store.append(key, bytes, durable)
                    }
                    None => WishAnswer::Failed(WishFailure::Io),
                }
            }
            WishKind::ShipJournal { through, .. } => self.ship(index, *through),
            WishKind::CleanTemps { keep, .. } => {
                if let Some(store) = self.stores.get_mut(index) {
                    store.temps.retain(|id, _| id.epoch >= *keep);
                }
                WishAnswer::Done
            }
            WishKind::ReadJournals
            | WishKind::Forget { .. }
            | WishKind::Scan { .. }
            | WishKind::Fetch { .. }
            | WishKind::Compare { .. }
            | WishKind::Pull { .. } => WishAnswer::Failed(WishFailure::Io),
        }
    }

    fn write_temp(
        &mut self,
        index: usize,
        id: WishId,
        (object, source): (ObjectId, Source),
    ) -> WishAnswer {
        let content = match source {
            Source::Incoming => {
                if !self.offered.contains(&keepsake_of(object)) {
                    return WishAnswer::Failed(WishFailure::Io);
                }
                object
            }
            Source::Place(from) => {
                let Some(from) = self
                    .store_index(from)
                    .and_then(|from| self.stores.get(from))
                else {
                    return WishAnswer::Failed(WishFailure::Io);
                };
                match from.files.get(&object) {
                    Some(file) if from.reachable() && !file.unreadable => file.content,
                    _ => return WishAnswer::Failed(WishFailure::Io),
                }
            }
        };
        let temp = Temp {
            content,
            durable: false,
            reported: false,
        };
        if let Some(store) = self.stores.get_mut(index) {
            let _old = store.temps.insert(id, temp);
        }
        WishAnswer::Done
    }

    fn sync_file(&mut self, index: usize, temp: WishId) -> WishAnswer {
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        let lies = store.medium.lies_about_flush;
        let Some(file) = store.temps.get_mut(&temp) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        file.reported = true;
        file.durable |= !lies;
        WishAnswer::Done
    }

    fn sync_folder(&mut self, index: usize, object: ObjectId) -> WishAnswer {
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        let lies = store.medium.lies_about_flush;
        match store.files.get_mut(&object) {
            None => WishAnswer::Failed(WishFailure::Io),
            Some(file) => {
                file.name_reported = true;
                file.name_durable |= !lies;
                WishAnswer::Done
            }
        }
    }

    fn publish(&mut self, index: usize, temp: WishId, object: ObjectId) -> WishAnswer {
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        let Some(written) = store.temps.get(&temp).cloned() else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        if let Some(existing) = store.files.get(&object) {
            if existing.content == written.content {
                let _gone = store.temps.remove(&temp);
                return WishAnswer::AlreadyThere;
            }
            return WishAnswer::Mismatch;
        }
        let _gone = store.temps.remove(&temp);
        let file = File {
            content: written.content,
            data_durable: written.durable,
            name_durable: false,
            data_reported: written.reported,
            name_reported: false,
            unreadable: false,
        };
        let _old = store.files.insert(object, file);
        WishAnswer::Published
    }

    fn read(&mut self, index: usize, object: ObjectId) -> WishAnswer {
        let Some(file) = self
            .stores
            .get(index)
            .and_then(|store| store.files.get(&object))
        else {
            return WishAnswer::NotFound;
        };
        if file.unreadable {
            return WishAnswer::Failed(WishFailure::Io);
        }
        WishAnswer::Hashed(file.content)
    }

    fn hold(&mut self, index: usize, object: ObjectId, duration: DurationMs) -> WishAnswer {
        let now = self.now;
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        if !store.spot.can_hold {
            return WishAnswer::Failed(WishFailure::Refused);
        }
        let until = store.clock(now).saturating_add(duration.0);
        let held = store.holds.entry(object).or_insert(0);
        *held = (*held).max(until);
        WishAnswer::Held {
            duration,
            holder_boot: store.boot,
        }
    }

    fn remove(&mut self, index: usize, object: ObjectId, not_after: TimeMs) -> WishAnswer {
        if self.host_now() > not_after {
            return WishAnswer::Failed(WishFailure::Refused);
        }
        let now = self.now;
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        let held = store
            .holds
            .get(&object)
            .is_some_and(|until| *until > store.clock(now));
        if held {
            return WishAnswer::Failed(WishFailure::Refused);
        }
        let _gone = store.files.remove(&object);
        WishAnswer::Removed
    }

    fn ship(&mut self, index: usize, through: RecordNo) -> WishAnswer {
        let Some(durable) = self
            .stores
            .get(index)
            .map(|store| !store.medium.lies_about_flush)
        else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        let mut wanted = Vec::new();
        for (other, store) in self.stores.iter().enumerate() {
            if other == index || store.lost {
                continue;
            }
            for (key, bytes) in store.sound_records() {
                if key.0 <= through.0 {
                    wanted.push((key, bytes));
                }
            }
        }
        let Some(store) = self.stores.get_mut(index) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        for (key, bytes) in wanted {
            if store.append(key, &bytes, durable) != WishAnswer::Done {
                return WishAnswer::Failed(WishFailure::JournalConflict);
            }
        }
        WishAnswer::Done
    }
}

/// Bytes that are not keepsake `n`, from a seed: what a flipped bit leaves.
pub fn noise(seed: u64) -> ObjectId {
    garbage(seed)
}
