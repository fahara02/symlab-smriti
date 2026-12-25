//! The edge of the simulated world: each wish carried out against the stores and the index, as
//! the store and layout crates will, with the faults of each place's medium.

use smriti_core::*;

use super::setup::{cut_short, garbage, size_of_object};
use super::store::{File, Temp};
use super::world::{World, header_key};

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
            } => self.index.scan(
                &self.cfg.settings,
                (*order, *after, *limit, *as_of),
                at_places,
            ),
            WishKind::Fetch { object } => {
                WishAnswer::Fetched(self.index.objects.get(object).cloned())
            }
            kind => {
                let index = self.store_index(kind.place().unwrap()).unwrap();
                if !self.stores[index].reachable() {
                    return Some(WishAnswer::Failed(WishFailure::Unreachable));
                }
                if self.rng.chance(self.stores[index].medium.io_errors) {
                    return Some(WishAnswer::Failed(WishFailure::Io));
                }
                self.at_place(index, wish)
            }
        };
        Some(answer)
    }

    fn at_place(&mut self, index: usize, wish: &Wish) -> WishAnswer {
        match &wish.kind {
            WishKind::WriteTemp { object, source, .. } => {
                self.write_temp(index, wish.id, *object, *source)
            }
            WishKind::SyncFile { temp, .. } => self.sync_file(index, *temp),
            WishKind::Publish { temp, object, .. } => self.publish(index, *temp, *object),
            WishKind::SyncFolder { object, .. } => {
                let lies = self.stores[index].medium.lies_about_flush;
                match self.stores[index].files.get_mut(object) {
                    None => WishAnswer::Failed(WishFailure::Io),
                    Some(file) => {
                        file.name_reported = true;
                        file.name_durable |= !lies;
                        WishAnswer::Done
                    }
                }
            }
            WishKind::ReadBack { object, .. } => self.read(index, *object, true),
            WishKind::Check { object, .. } => self.read(index, *object, false),
            WishKind::SetAside { object, .. } => {
                let store = &mut self.stores[index];
                if let Some(file) = store.files.remove(object) {
                    store.aside.push((*object, file.content));
                }
                WishAnswer::Done
            }
            WishKind::Hold {
                object, duration, ..
            } => {
                let now = self.now;
                let store = &mut self.stores[index];
                if !store.spot.can_hold {
                    return WishAnswer::Failed(WishFailure::Refused);
                }
                let until = store.clock(now) + duration.0;
                let held = store.holds.entry(*object).or_insert(0);
                *held = (*held).max(until);
                WishAnswer::Held {
                    duration: *duration,
                    holder_boot: store.boot,
                }
            }
            WishKind::Remove {
                object, not_after, ..
            } => self.remove(index, *object, *not_after),
            WishKind::AppendJournal { bytes, .. } => {
                let Some(key) = header_key(bytes) else {
                    return WishAnswer::Failed(WishFailure::Io);
                };
                let durable = !self.stores[index].medium.lies_about_flush;
                self.stores[index].append(key, bytes, durable)
            }
            WishKind::ShipJournal { through, .. } => self.ship(index, *through),
            WishKind::CleanTemps { keep, .. } => {
                self.stores[index].temps.retain(|id, _| id.epoch >= *keep);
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
        object: ObjectId,
        source: Source,
    ) -> WishAnswer {
        let medium = self.stores[index].medium;
        if self.rng.chance(medium.full) {
            return WishAnswer::Failed(WishFailure::Full);
        }
        let mut content = match source {
            Source::Incoming => {
                if !self.offered.contains(&object) {
                    return WishAnswer::Failed(WishFailure::Io);
                }
                object
            }
            Source::Place(from) => {
                let Some(from) = self.store_index(from) else {
                    return WishAnswer::Failed(WishFailure::Io);
                };
                let from = &self.stores[from];
                match from.files.get(&object) {
                    Some(file) if from.reachable() && !file.unreadable => file.content,
                    _ => return WishAnswer::Failed(WishFailure::Io),
                }
            }
        };
        if self.rng.chance(medium.torn_writes) {
            content = garbage(self.rng.next());
        }
        if medium.narrow_bytes > 0 && size_of_object(object) > medium.narrow_bytes {
            content = cut_short(object);
        }
        if self.rng.chance(medium.misdirected_writes) {
            content = garbage(self.rng.next());
            self.misdirect(index);
        }
        let temp = Temp {
            content,
            durable: false,
            reported: false,
        };
        self.stores[index].temps.insert(id, temp);
        WishAnswer::Done
    }

    fn sync_file(&mut self, index: usize, temp: WishId) -> WishAnswer {
        let medium = self.stores[index].medium;
        let fails = self.rng.chance(medium.flush_fails);
        let noise = garbage(self.rng.next());
        let Some(file) = self.stores[index].temps.get_mut(&temp) else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        if fails {
            file.content = noise;
            return WishAnswer::Failed(WishFailure::FlushFailed);
        }
        file.reported = true;
        file.durable |= !medium.lies_about_flush;
        WishAnswer::Done
    }

    fn publish(&mut self, index: usize, temp: WishId, object: ObjectId) -> WishAnswer {
        let store = &mut self.stores[index];
        let Some(written) = store.temps.get(&temp).cloned() else {
            return WishAnswer::Failed(WishFailure::Io);
        };
        if let Some(existing) = store.files.get(&object) {
            if existing.content == written.content {
                store.temps.remove(&temp);
                return WishAnswer::AlreadyThere;
            }
            return WishAnswer::Mismatch;
        }
        store.temps.remove(&temp);
        store.files.insert(
            object,
            File {
                content: written.content,
                data_durable: written.durable,
                name_durable: false,
                data_reported: written.reported,
                name_reported: false,
                unreadable: false,
            },
        );
        WishAnswer::Published
    }

    fn read(&mut self, index: usize, object: ObjectId, read_back: bool) -> WishAnswer {
        let place = self.stores[index].id();
        let Some(file) = self.stores[index].files.get(&object).cloned() else {
            self.witnessing.said_missing.insert((place, object));
            return WishAnswer::NotFound;
        };
        if file.unreadable {
            return WishAnswer::Failed(WishFailure::Io);
        }
        let proven = file.content == object && file.data_reported && file.name_reported;
        if read_back && proven {
            self.witnessing.proven.insert((place, object));
        }
        WishAnswer::Hashed(file.content)
    }

    fn remove(&mut self, index: usize, object: ObjectId, not_after: TimeMs) -> WishAnswer {
        if self.host_now() > not_after {
            return WishAnswer::Failed(WishFailure::Refused);
        }
        let now = self.now;
        let store = &self.stores[index];
        if store
            .holds
            .get(&object)
            .is_some_and(|until| *until > store.clock(now))
        {
            return WishAnswer::Failed(WishFailure::Refused);
        }
        let place = store.id();
        self.check_removal(index, object);
        self.stores[index].files.remove(&object);
        self.witnessing.removals.push((place, object, now));
        WishAnswer::Removed
    }

    fn ship(&mut self, index: usize, through: RecordNo) -> WishAnswer {
        let durable = !self.stores[index].medium.lies_about_flush;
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
        for (key, bytes) in wanted {
            if self.stores[index].append(key, &bytes, durable) != WishAnswer::Done {
                return WishAnswer::Failed(WishFailure::JournalConflict);
            }
        }
        WishAnswer::Done
    }
}
