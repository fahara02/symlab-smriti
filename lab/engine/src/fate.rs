//! Fate: what the visitor does to the world. Each fault changes only the places, as it would
//! in a house; the archive is told only what a real edge would see (a place went away, came
//! back, restarted). Whether it notices the rest is up to the archive.

use smriti_core::*;

use crate::edge::noise;
use crate::notes::Note;
use crate::support::setup::object;
use crate::world::{DRY_OUT_MS, Happening, KEEPSAKES, REPLACE_AFTER_MS, World, settings_for};

/// What the world says to a fault: done, or why not.
pub type Verdict = Result<(), &'static str>;

impl World {
    fn dealt(&mut self, name: &'static str, place: Option<usize>, n: u64) {
        *self.faults.entry(name).or_insert(0) += 1;
        self.note(Note::new("fate").named(name).at_place(place).keepsake(n));
    }

    fn live(&self, index: usize) -> Result<(), &'static str> {
        match self.stores.get(index) {
            None => Err("no-such-place"),
            Some(store) if store.lost => Err("place-lost"),
            Some(_) => Ok(()),
        }
    }

    /// The places on the same device as `index`: a dead disk takes every folder on it.
    fn same_device(&self, index: usize) -> Vec<usize> {
        let Some(device) = self.stores.get(index).map(|store| store.spot.device) else {
            return Vec::new();
        };
        (0..self.stores.len())
            .filter(|other| {
                self.stores
                    .get(*other)
                    .is_some_and(|s| s.spot.device == device)
            })
            .collect()
    }

    fn lose(&mut self, index: usize, back_in_ms: u64) {
        let Some(store) = self.stores.get_mut(index) else {
            return;
        };
        store.files.clear();
        store.temps.clear();
        store.journal.clear();
        store.holds.clear();
        store.aside.clear();
        store.lost = true;
        store.medium = Default::default();
        self.tell_away(index);
        let at = self.now.saturating_add(back_in_ms);
        let _old = self.replace_at.insert(index, at);
        self.at(at, Happening::Replace(index));
    }

    /// The disk under `index` dies, and every folder on it with it.
    pub fn kill_disk(&mut self, index: usize) -> Verdict {
        self.live(index)?;
        for gone in self.same_device(index) {
            self.lose(gone, REPLACE_AFTER_MS);
        }
        self.dealt("disk-died", Some(index), 0);
        Ok(())
    }

    /// Water in the house of `index`: every place there is lost.
    pub fn flood(&mut self, index: usize) -> Verdict {
        let site = self
            .stores
            .get(index)
            .map(|store| store.spot.site)
            .ok_or("no-such-place")?;
        let here: Vec<usize> = (0..self.stores.len())
            .filter(|i| {
                self.stores
                    .get(*i)
                    .is_some_and(|s| s.spot.site == site && !s.lost)
            })
            .collect();
        if here.is_empty() {
            return Err("place-lost");
        }
        for gone in here {
            self.lose(gone, DRY_OUT_MS);
        }
        self.dealt("flood", Some(index), 0);
        Ok(())
    }

    /// A tidy cousin deletes keepsake `n` from `index` by hand.
    pub fn delete_by_hand(&mut self, n: u64, index: usize) -> Verdict {
        self.live(index)?;
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        store.files.remove(&object(n)).ok_or("no-file")?;
        self.dealt("deleted-by-hand", Some(index), n);
        Ok(())
    }

    /// A bit flips in keepsake `n` at `index`: the file is there, with other bytes.
    pub fn flip_bit(&mut self, n: u64, index: usize) -> Verdict {
        self.live(index)?;
        let seed = self.rng.next();
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        let file = store.files.get_mut(&object(n)).ok_or("no-file")?;
        file.content = noise(seed);
        self.dealt("bit-flipped", Some(index), n);
        Ok(())
    }

    /// A sector under keepsake `n` at `index` goes bad: reading it fails.
    pub fn bad_sector(&mut self, n: u64, index: usize) -> Verdict {
        self.live(index)?;
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        let file = store.files.get_mut(&object(n)).ok_or("no-file")?;
        file.unreadable = true;
        self.dealt("bad-sector", Some(index), n);
        Ok(())
    }

    /// The power fails at the device of `index`: what never reached the medium is gone.
    pub fn power_cut(&mut self, index: usize) -> Verdict {
        self.live(index)?;
        for hit in self.same_device(index) {
            let mut rng = self.rng.clone();
            if let Some(store) = self.stores.get_mut(hit) {
                store.power_cut(&mut rng);
            }
            self.rng = rng;
            self.tell_attached(hit);
        }
        self.dealt("power-cut", Some(index), 0);
        Ok(())
    }

    /// The place's medium starts, or stops, saying "flushed" without keeping anything.
    pub fn set_lying(&mut self, index: usize, lies: bool) -> Verdict {
        self.live(index)?;
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        store.medium.lies_about_flush = lies;
        self.dealt(if lies { "lies-on" } else { "lies-off" }, Some(index), 0);
        Ok(())
    }

    /// The place is unplugged, or plugged back in.
    pub fn set_plugged(&mut self, index: usize, plugged: bool) -> Verdict {
        self.live(index)?;
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        if store.attached == plugged {
            return Err("already");
        }
        store.attached = plugged;
        if plugged {
            self.tell_attached(index);
        } else {
            self.tell_away(index);
        }
        self.dealt(
            if plugged { "plugged" } else { "unplugged" },
            Some(index),
            0,
        );
        Ok(())
    }

    /// Someone restores last New Year's image over the place: old files, old journal.
    pub fn restore_image(&mut self, index: usize) -> Verdict {
        self.live(index)?;
        let image = self
            .images
            .get(index)
            .cloned()
            .flatten()
            .ok_or("no-image")?;
        let store = self.stores.get_mut(index).ok_or("no-such-place")?;
        store.files = image.files;
        store.journal = image.journal;
        store.aside = image.aside;
        store.temps.clear();
        store.restart();
        self.tell_attached(index);
        self.dealt("old-image", Some(index), 0);
        Ok(())
    }

    /// The engine stops dead mid-step and starts again from the journals.
    pub fn crash_engine(&mut self) -> Verdict {
        if self.archive.is_none() {
            return Err("already");
        }
        self.crash(1_500);
        self.dealt("engine-crash", None, 0);
        Ok(())
    }

    /// A person approves removing keepsake `n`'s copy at `index`, to free room there.
    pub fn approve_removal(&mut self, n: u64, index: usize) -> Verdict {
        if n == 0 || n > KEEPSAKES {
            return Err("no-such-keepsake");
        }
        let place = self
            .stores
            .get(index)
            .map(|store| store.id())
            .ok_or("no-such-place")?;
        let object = object(n);
        let step = self.step(Command::Decide(Decision::ApproveRemoval { object, place }));
        match step.answer {
            Answer::Refused(_) | Answer::Fault(_) => Err("refused"),
            Answer::Taken | Answer::AlreadyHad => {
                self.dealt("asked-removal", Some(index), n);
                Ok(())
            }
        }
    }

    /// A person asks the archive to check every copy at `index` now.
    pub fn check_now(&mut self, index: usize) -> Verdict {
        self.live(index)?;
        let place = self
            .stores
            .get(index)
            .map(|store| store.id())
            .ok_or("no-such-place")?;
        let _asked = self.step(Command::CheckPlace(place));
        self.dealt("asked-check", Some(index), 0);
        Ok(())
    }

    /// A new disk is fitted at a lost place now, without waiting.
    pub fn fit_new(&mut self, index: usize) -> Verdict {
        if !self.stores.get(index).is_some_and(|store| store.lost) {
            return Err("not-lost");
        }
        self.replace(index);
        Ok(())
    }

    /// The archive is restarted counting copies at another level.
    pub fn count_by(&mut self, level: DomainLevel) -> Verdict {
        if self.draft.count_level == level {
            return Err("already");
        }
        self.draft = settings_for(level);
        self.crash(500);
        self.dealt(
            match level {
                DomainLevel::Volume => "count-folders",
                DomainLevel::Device => "count-disks",
                DomainLevel::Site => "count-houses",
            },
            None,
            0,
        );
        Ok(())
    }
}
