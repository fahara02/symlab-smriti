//! Faults, and the fault atlas: a destructive fault is applied only if afterwards every
//! accepted object (and every object with a copy read back whole, whose receipt may be on its
//! way) still has an intact, durable copy somewhere and every committed journal
//! record is still held soundly and durably somewhere, so a broken check is a real fault of
//! the core and never a world with nothing left to save. Copies under removal are not touched:
//! damage between a witness's check and the removal is a race no archive can close.

use std::collections::BTreeMap;

use smriti_core::*;

use super::setup::{DAY_MS, StandHash, garbage};
use super::store::Store;
use super::world::{FaultKind, Happening, World};

impl World {
    pub fn fault(&mut self, kind: FaultKind) {
        let applied = match kind {
            FaultKind::Corruption => self.file_fault(FileFault::Corrupt),
            FaultKind::HandRemoval => self.file_fault(FileFault::Remove),
            FaultKind::LatentError => self.file_fault(FileFault::Unreadable),
            FaultKind::PlaceLoss => self.place_loss(),
            FaultKind::Away => self.away(),
            FaultKind::PowerCut => self.power_cut(),
            FaultKind::HolderRestart => self.holder_restart(),
            FaultKind::CoreCrash => {
                if self.archive.is_some() {
                    self.crash();
                    true
                } else {
                    false
                }
            }
            FaultKind::ClockJump => {
                self.host_offset += self.rng.between(1_000, 2 * DAY_MS);
                true
            }
            FaultKind::OldDisk => self.old_disk(),
            FaultKind::NarrowField => self.narrow_field(),
        };
        if applied {
            *self.faults.entry(kind.name()).or_insert(0) += 1;
        }
    }

    /// True while a copy of the object may be under a removal: held somewhere, or with a
    /// removal asked for.
    pub fn busy(&self, object: ObjectId) -> bool {
        let held = self.stores.iter().any(|store| {
            store
                .holds
                .get(&object)
                .is_some_and(|until| *until > store.clock(self.now))
        });
        held || self.removal_wishes.values().any(|busy| *busy == object)
    }

    fn store_busy(&self, index: usize) -> bool {
        self.stores[index]
            .files
            .keys()
            .any(|object| self.busy(*object))
    }

    /// True when, with `stores` as they would be, nothing accepted or committed is gone.
    pub fn atlas_allows(&self, stores: &[Store]) -> bool {
        let proven = self.witnessing.proven.iter().map(|(_, object)| object);
        let objects = self.accepted.iter().chain(proven).all(|object| {
            stores.iter().any(|store| {
                !store.lost && store.intact_durable(*object) && !self.removed_at(*object, store)
            })
        });
        objects && self.records_survive(stores) && journals_agree(stores)
    }

    /// True when the index holds the object's copy at `store` as removed by decision: a file
    /// there (an old disk brought it back) is no copy of the archive.
    fn removed_at(&self, object: ObjectId, store: &Store) -> bool {
        self.index
            .objects
            .get(&object)
            .is_some_and(|record| record.copy_at(store.id()) == Some(CopyState::Removed))
    }

    fn records_survive(&self, stores: &[Store]) -> bool {
        self.committed.iter().all(|key| {
            stores.iter().any(|store| {
                !store.lost
                    && store.journal.get(key).is_some_and(|record| {
                        record.durable
                            && SealedRecord::from_bytes(&record.bytes, &StandHash).is_ok()
                    })
            })
        })
    }

    /// Damages one random file of a random place, if the atlas allows.
    fn file_fault(&mut self, fault: FileFault) -> bool {
        let index = self.rng.below(self.stores.len() as u64) as usize;
        let objects: Vec<ObjectId> = self.stores[index].files.keys().copied().collect();
        if objects.is_empty() || self.stores[index].lost {
            return false;
        }
        let object = *self.rng.pick(&objects);
        if self.busy(object) {
            return false;
        }
        let noise = garbage(self.rng.next());
        let mut after = self.stores.clone();
        match fault {
            FileFault::Remove => {
                after[index].files.remove(&object);
            }
            FileFault::Corrupt => {
                if let Some(file) = after[index].files.get_mut(&object) {
                    file.content = noise;
                }
            }
            FileFault::Unreadable => {
                if let Some(file) = after[index].files.get_mut(&object) {
                    file.unreadable = true;
                }
            }
        }
        if !self.atlas_allows(&after) {
            return false;
        }
        self.stores = after;
        true
    }

    /// A misdirected write lands on another file of the place, if the atlas allows.
    pub fn misdirect(&mut self, index: usize) {
        let objects: Vec<ObjectId> = self.stores[index].files.keys().copied().collect();
        if objects.is_empty() {
            return;
        }
        let object = *self.rng.pick(&objects);
        if self.busy(object) {
            return;
        }
        let noise = garbage(self.rng.next());
        let mut after = self.stores.clone();
        if let Some(file) = after[index].files.get_mut(&object) {
            file.content = noise;
        }
        if self.atlas_allows(&after) {
            self.stores = after;
        }
    }

    fn pick_store(&mut self, wanted: impl Fn(&Store) -> bool) -> Option<usize> {
        let candidates: Vec<usize> = (0..self.stores.len())
            .filter(|index| wanted(&self.stores[*index]))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        Some(*self.rng.pick(&candidates))
    }

    fn place_loss(&mut self) -> bool {
        let Some(index) = self.pick_store(|store| !store.lost) else {
            return false;
        };
        if self.store_busy(index) {
            return false;
        }
        let mut after = self.stores.clone();
        let store = &mut after[index];
        store.files.clear();
        store.temps.clear();
        store.journal.clear();
        store.holds.clear();
        store.lost = true;
        if !self.atlas_allows(&after) {
            return false;
        }
        self.stores = after;
        self.tell_away(index);
        let at = self.now + self.rng.between(1, 20) * DAY_MS;
        self.at(at, Happening::Replace(index));
        true
    }

    fn tell_away(&mut self, index: usize) {
        let place = self.stores[index].id();
        if self.archive.is_some() {
            self.step(Command::Place(PlaceChange::Away { place }));
        }
    }

    fn away(&mut self) -> bool {
        let Some(index) = self.pick_store(Store::reachable) else {
            return false;
        };
        self.stores[index].attached = false;
        self.tell_away(index);
        let days = if self.stores[index].spot.offline_only {
            60
        } else {
            3
        };
        let at = self.now + self.rng.between(DAY_MS / 24, days * DAY_MS);
        self.at(at, Happening::Return(index));
        true
    }

    fn power_cut(&mut self) -> bool {
        let Some(index) = self.pick_store(|store| !store.lost) else {
            return false;
        };
        if self.store_busy(index) {
            return false;
        }
        let mut after = self.stores.clone();
        let mut rng = self.rng.clone();
        after[index].power_cut(&mut rng);
        if !self.atlas_allows(&after) {
            return false;
        }
        self.rng = rng;
        self.stores = after;
        self.tell_attached(index);
        true
    }

    fn tell_attached(&mut self, index: usize) {
        let store = &self.stores[index];
        let (place, holder_boot) = (store.id(), store.boot);
        if store.reachable() && self.archive.is_some() {
            self.step(Command::Place(PlaceChange::Attached { place, holder_boot }));
        }
    }

    fn holder_restart(&mut self) -> bool {
        let Some(index) = self.pick_store(|store| store.reachable() && store.spot.can_hold) else {
            return false;
        };
        self.stores[index].restart();
        self.tell_attached(index);
        true
    }

    fn old_disk(&mut self) -> bool {
        let Some(index) = self.pick_store(|store| !store.lost && store.snapshot.is_some()) else {
            return false;
        };
        if self.store_busy(index) {
            return false;
        }
        let mut after = self.stores.clone();
        let store = &mut after[index];
        let (files, journal) = store.snapshot.clone().unwrap();
        store.files = files;
        store.journal = journal;
        store.temps.clear();
        store.restart();
        if !self.atlas_allows(&after) {
            return false;
        }
        self.stores = after;
        self.tell_attached(index);
        true
    }
}

impl World {
    /// A place starts to cut short every object above a hidden size, answering success all the
    /// same; files of that kind it held are cut short too (a migration through the narrow
    /// field), if the atlas allows. Sticky until the calm end.
    fn narrow_field(&mut self) -> bool {
        let Some(index) = self.pick_store(|store| !store.lost && store.medium.narrow_bytes == 0)
        else {
            return false;
        };
        if self.store_busy(index) {
            return false;
        }
        let limit = 1_000 + self.rng.between(1, self.cfg.objects.max(1));
        let mut after = self.stores.clone();
        narrow(&mut after[index], limit);
        if !self.atlas_allows(&after) {
            return false;
        }
        self.stores = after;
        true
    }
}

/// Makes `store` cut short every object above `limit` bytes, and cuts short those it holds.
pub fn narrow(store: &mut Store, limit: u64) {
    store.medium.narrow_bytes = limit;
    for (object, file) in &mut store.files {
        if super::setup::size_of_object(*object) > limit && file.content == *object {
            file.content = super::setup::cut_short(*object);
        }
    }
}

/// What happens to one file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FileFault {
    Corrupt,
    Remove,
    Unreadable,
}

/// True when no two places hold different sound records under one (number, writer): an old
/// disk may bring back only records the others agree with.
fn journals_agree(stores: &[Store]) -> bool {
    let mut seen: BTreeMap<(u64, PlaceId), Vec<u8>> = BTreeMap::new();
    for store in stores.iter().filter(|store| !store.lost) {
        for (key, bytes) in store.sound_records() {
            match seen.get(&key) {
                Some(other) if *other != bytes => return false,
                Some(_) => {}
                None => {
                    seen.insert(key, bytes);
                }
            }
        }
    }
    true
}
