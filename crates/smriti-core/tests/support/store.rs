//! Simulated places: files under their final names, temporary files, the journal, holds on the
//! place's own clock, and sticky faults. Wishes are carried out here as a real edge would, with
//! the faults of the medium: flushes that lie, torn and misdirected writes, unreadable sectors,
//! full disks.

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;

use super::rng::Rng;
use super::setup::{Spot, StandHash, garbage};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// The bytes, by the id they hash to.
    pub content: ObjectId,
    /// True once the data reached the medium.
    pub data_durable: bool,
    /// True once the name reached the medium.
    pub name_durable: bool,
    /// The core was told the data were flushed.
    pub data_reported: bool,
    /// The core was told the folder was flushed.
    pub name_reported: bool,
    /// Reading fails (a latent sector error).
    pub unreadable: bool,
}

impl File {
    pub fn durable(&self) -> bool {
        self.data_durable && self.name_durable
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Temp {
    pub content: ObjectId,
    pub durable: bool,
    pub reported: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalFile {
    pub bytes: Vec<u8>,
    pub durable: bool,
}

/// Sticky faults of one place, in thousandths per operation unless named otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Medium {
    /// Flushes say done and keep nothing (lost fsync), always.
    pub lies_about_flush: bool,
    pub flush_fails: u64,
    pub torn_writes: u64,
    pub misdirected_writes: u64,
    pub full: u64,
    pub io_errors: u64,
    /// A field too narrow for one kind of object: every object larger than this many bytes is
    /// cut short when written, while the place answers that all went well (0: off).
    pub narrow_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Store {
    pub spot: Spot,
    pub files: BTreeMap<ObjectId, File>,
    pub aside: Vec<(ObjectId, ObjectId)>,
    pub temps: BTreeMap<WishId, Temp>,
    pub journal: BTreeMap<(u64, PlaceId), JournalFile>,
    pub bad_journal: Vec<Vec<u8>>,
    /// Holds, until a moment on the place's own clock.
    pub holds: BTreeMap<ObjectId, u64>,
    pub boot: u64,
    /// The place's clock rate, in millionths of true time.
    pub rate_ppm: u64,
    pub clock_offset: u64,
    pub attached: bool,
    pub lost: bool,
    pub medium: Medium,
    /// An old copy of the files and journal, to restore later.
    pub snapshot: Option<(
        BTreeMap<ObjectId, File>,
        BTreeMap<(u64, PlaceId), JournalFile>,
    )>,
}

impl Store {
    pub fn new(spot: Spot) -> Store {
        Store {
            spot,
            files: BTreeMap::new(),
            aside: Vec::new(),
            temps: BTreeMap::new(),
            journal: BTreeMap::new(),
            bad_journal: Vec::new(),
            holds: BTreeMap::new(),
            boot: 1,
            rate_ppm: 1_000_000,
            clock_offset: 0,
            attached: true,
            lost: false,
            medium: Medium::default(),
            snapshot: None,
        }
    }

    pub fn id(&self) -> PlaceId {
        self.spot.place
    }

    pub fn reachable(&self) -> bool {
        self.attached && !self.lost
    }

    /// The place's own monotonic clock at true time `now`.
    pub fn clock(&self, now: u64) -> u64 {
        self.clock_offset + (now as u128 * self.rate_ppm as u128 / 1_000_000) as u64
    }

    pub fn intact(&self, object: ObjectId) -> bool {
        self.files
            .get(&object)
            .is_some_and(|file| file.content == object && !file.unreadable)
    }

    pub fn intact_durable(&self, object: ObjectId) -> bool {
        self.files
            .get(&object)
            .is_some_and(|file| file.content == object && !file.unreadable && file.durable())
    }

    /// A power cut: what never reached the medium is lost or torn, holds are forgotten and the
    /// holder restarts.
    pub fn power_cut(&mut self, rng: &mut Rng) {
        self.temps.retain(|_, temp| temp.durable);
        let mut torn = Vec::new();
        self.files.retain(|object, file| {
            if file.durable() {
                return true;
            }
            if file.name_durable && !file.data_durable && rng.chance(500) {
                torn.push(*object);
                return true;
            }
            false
        });
        for object in torn {
            if let Some(file) = self.files.get_mut(&object) {
                file.content = garbage(rng.next());
                file.data_durable = true;
            }
        }
        let mut cut = Vec::new();
        self.journal.retain(|key, record| {
            if record.durable {
                return true;
            }
            if rng.chance(300) {
                cut.push((*key, record.bytes.clone()));
            }
            false
        });
        for (key, mut bytes) in cut {
            bytes.truncate(bytes.len() / 2);
            self.journal.insert(
                key,
                JournalFile {
                    bytes,
                    durable: true,
                },
            );
        }
        self.restart();
    }

    pub fn restart(&mut self) {
        self.holds.clear();
        self.boot += 1;
    }

    /// Sound records of the journal.
    pub fn sound_records(&self) -> Vec<((u64, PlaceId), Vec<u8>)> {
        self.journal
            .iter()
            .filter(|(_, record)| SealedRecord::from_bytes(&record.bytes, &StandHash).is_ok())
            .map(|(key, record)| (*key, record.bytes.clone()))
            .collect()
    }

    /// Appends a record; an unsound record under the same key is moved aside, a sound one with
    /// other bytes is a conflict.
    pub fn append(&mut self, key: (u64, PlaceId), bytes: &[u8], durable: bool) -> WishAnswer {
        if let Some(existing) = self.journal.get(&key) {
            if existing.bytes == bytes {
                return WishAnswer::Done;
            }
            if SealedRecord::from_bytes(&existing.bytes, &StandHash).is_ok() {
                return WishAnswer::Failed(WishFailure::JournalConflict);
            }
            let bad = existing.bytes.clone();
            self.bad_journal.push(bad);
        }
        let record = JournalFile {
            bytes: bytes.to_vec(),
            durable,
        };
        self.journal.insert(key, record);
        WishAnswer::Done
    }
}

/// The (number, writer) of a record's bytes, if they read as a record at all.
pub fn record_key(bytes: &[u8]) -> Option<(u64, PlaceId)> {
    SealedRecord::from_bytes(bytes, &StandHash)
        .ok()
        .map(|sealed| (sealed.record.number.0, sealed.record.writer))
}

/// What the stores tell the checks while they carry out wishes.
#[derive(Clone, Debug, Default)]
pub struct Witnessing {
    /// Copies whose write was flushed, published, its folder flushed and read back whole.
    pub proven: BTreeSet<(PlaceId, ObjectId)>,
    /// Copies the stores said were not there, when asked.
    pub said_missing: BTreeSet<(PlaceId, ObjectId)>,
    /// Removals carried out: (place, object, true moment).
    pub removals: Vec<(PlaceId, ObjectId, u64)>,
}
