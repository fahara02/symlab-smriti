//! The world as the page draws it: each place with its real files (the truth), each keepsake
//! with what the archive believes (its record, folded from committed facts by the core's own
//! fold), the copies the core counts, and the core's own loss-risk number.

use smriti_core::*;

use crate::json::Json;
use crate::support::setup::object;
use crate::world::{KEEPSAKES, World};

/// What the archive's record says of one copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Belief {
    /// No record of a copy at the place.
    None,
    Verified {
        fresh: bool,
    },
    Damaged,
    Missing,
    SetAside,
    Removed,
}

impl Belief {
    pub fn word(self) -> &'static str {
        match self {
            Belief::None => "none",
            Belief::Verified { fresh: true } => "verified",
            Belief::Verified { fresh: false } => "stale",
            Belief::Damaged => "damaged",
            Belief::Missing => "missing",
            Belief::SetAside => "aside",
            Belief::Removed => "removed",
        }
    }
}

impl World {
    /// The copies the archive counts for keepsake `n`, by its own rule.
    pub fn counted(&self, n: u64) -> u64 {
        self.index.objects.get(&object(n)).map_or(0, |record| {
            valid_count(record, &self.index.places, self.level(), self.host_now())
        })
    }

    pub fn target(&self) -> u64 {
        self.draft.copies_target
    }

    /// What the archive believes of keepsake `n`'s copy at `index`.
    pub fn belief(&self, n: u64, index: usize) -> Belief {
        let Some(place) = self.stores.get(index).map(|store| store.id()) else {
            return Belief::None;
        };
        let Some(record) = self.index.objects.get(&object(n)) else {
            return Belief::None;
        };
        let Some(copy) = record.copies.iter().find(|copy| copy.place == place) else {
            return Belief::None;
        };
        match copy.state {
            CopyState::Verified { .. } => Belief::Verified {
                fresh: is_fresh(copy, &self.index.places, self.host_now()),
            },
            CopyState::Damaged { .. } => Belief::Damaged,
            CopyState::Missing { .. } => Belief::Missing,
            CopyState::SetAside => Belief::SetAside,
            CopyState::Removed => Belief::Removed,
        }
    }

    /// The truth of keepsake `n`'s file at `index`: none, whole, damaged or unreadable.
    pub fn truth(&self, n: u64, index: usize) -> &'static str {
        let id = object(n);
        match self
            .stores
            .get(index)
            .and_then(|store| store.files.get(&id))
        {
            None => "none",
            Some(file) if file.unreadable => "unreadable",
            Some(file) if file.content == id => "whole",
            Some(_) => "damaged",
        }
    }

    /// The core's chance of losing keepsake `n` within a year, in parts per billion.
    pub fn risk(&self, n: u64) -> u64 {
        self.index
            .objects
            .get(&object(n))
            .map_or(PartsPerBillion::CERTAIN.0, |record| {
                loss_chance(record, &self.index.places, self.host_now()).0
            })
    }

    /// When the oldest check of a verified copy at `index` runs out of its place's age limit,
    /// in milliseconds from now (0 when it has run out already); none with no verified copy.
    pub fn next_check_due(&self, index: usize) -> Option<u64> {
        let store = self.stores.get(index)?;
        let now = self.host_now();
        self.index
            .objects
            .values()
            .flat_map(|record| record.copies.iter())
            .filter(|copy| copy.place == store.id())
            .filter_map(|copy| match copy.state {
                CopyState::Verified { at } => Some(at.0.saturating_add(store.spot.check_age_ms)),
                _ => None,
            })
            .min()
            .map(|due| due.saturating_sub(now.0))
    }

    /// Everything the page draws, as JSON. Notes after `since` only.
    pub fn report(&self, since: u64) -> String {
        let mut out = Json::new();
        out.open_object();
        out.key("now").number(self.now);
        out.key("running")
            .boolean(self.archive.as_ref().is_some_and(Archive::is_running));
        out.key("open").boolean(self.archive.is_some());
        out.key("level").text(level_word(self.level()));
        out.key("target").number(self.target());
        out.key("steps").number(self.steps);
        out.key("wishes").number(self.wishes);
        out.key("inFlight").number(
            self.archive
                .as_ref()
                .map_or(0, |a| a.wishes_in_flight() as u64),
        );
        out.key("imageYear").number(self.images_year);
        self.write_places(&mut out);
        self.write_keepsakes(&mut out);
        out.key("notes").open_list();
        for note in self.notes.iter().filter(|note| note.seq > since) {
            note.write(&mut out);
        }
        out.close_list();
        out.key("records").open_list();
        for record in &self.records {
            record.write(&mut out);
        }
        out.close_list();
        out.close_object();
        out.finish()
    }

    fn write_places(&self, out: &mut Json) {
        out.key("places").open_list();
        for (index, store) in self.stores.iter().enumerate() {
            out.open_object();
            out.key("site").number(u64::from(store.spot.site));
            out.key("device").number(u64::from(store.spot.device));
            out.key("attached").boolean(store.attached);
            out.key("lost").boolean(store.lost);
            out.key("lies").boolean(store.medium.lies_about_flush);
            out.key("boot").number(store.boot);
            out.key("journal").number(store.journal.len() as u64);
            out.key("aside").number(store.aside.len() as u64);
            out.key("checkDays")
                .number(store.spot.check_age_ms / crate::support::setup::DAY_MS);
            out.key("hasImage")
                .boolean(self.images.get(index).is_some_and(Option::is_some));
            match self.replace_at.get(&index) {
                Some(at) => out.key("backAt").number(*at),
                None => out.key("backAt").null(),
            };
            match self.next_check_due(index) {
                Some(due) => out.key("checkDue").number(due),
                None => out.key("checkDue").null(),
            };
            out.close_object();
        }
        out.close_list();
    }

    fn write_keepsakes(&self, out: &mut Json) {
        out.key("keepsakes").open_list();
        for n in 1..=KEEPSAKES {
            let record = self.index.objects.get(&object(n));
            out.open_object();
            out.key("n").number(n);
            out.key("offered").boolean(self.offered.contains(&n));
            out.key("accepted").boolean(record.is_some());
            out.key("receipt").boolean(self.receipted.contains(&n));
            out.key("counted").number(self.counted(n));
            out.key("intact").number(self.intact_copies(n) as u64);
            out.key("risk").number(self.risk(n));
            out.key("approvals")
                .number(record.map_or(0, |r| r.approvals.len() as u64));
            out.key("witnesses")
                .number(record.map_or(0, |r| r.witnesses.len() as u64));
            out.key("copies").open_list();
            for index in 0..self.stores.len() {
                out.open_object();
                out.key("belief").text(self.belief(n, index).word());
                out.key("truth").text(self.truth(n, index));
                let approved = record.is_some_and(|r| {
                    self.stores
                        .get(index)
                        .is_some_and(|s| r.approvals.contains(&s.id()))
                });
                out.key("approved").boolean(approved);
                out.close_object();
            }
            out.close_list();
            out.close_object();
        }
        out.close_list();
    }
}

pub fn level_word(level: DomainLevel) -> &'static str {
    match level {
        DomainLevel::Volume => "folder",
        DomainLevel::Device => "disk",
        DomainLevel::Site => "house",
    }
}
