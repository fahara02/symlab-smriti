//! The simulated world. From one seed it makes a domain tree of places with their media, a
//! stream of offered objects, a person who decides, and faults of every kind on one ordered
//! queue of moments; so a seed is a run. Time is event-driven: the world jumps to the next
//! happening, so years pass in a moment.

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;

use super::index::Index;
use super::rng::Rng;
use super::setup::*;
use super::store::{Medium, Store, Witnessing};
use super::swarm::Swarm;

#[derive(Clone, Debug)]
pub struct Config {
    pub seed: u64,
    pub spots: Vec<Spot>,
    pub objects: u64,
    /// The time of offers and faults.
    pub run_ms: u64,
    /// The calm time after it, in which everything is put right.
    pub settle_ms: u64,
    pub swarm: Swarm,
    pub settings: SettingsDraft,
    /// Media and offline marks declared after the tree.
    pub attributes: Vec<PlaceAttributes>,
    /// Disks declared as one device after the tree.
    pub groups: Vec<DeviceGroup>,
}

impl Config {
    /// A random tree, fault mix and length, all from the seed.
    pub fn random(seed: u64) -> Config {
        let mut rng = Rng::new(seed.wrapping_mul(31).wrapping_add(7));
        let sites = rng.between(2, 3) as u32;
        let mut spots = Vec::new();
        let mut device = 0;
        let mut volume = 0;
        for site in 0..sites {
            for _ in 0..rng.between(1, 2) {
                for _ in 0..rng.between(1, 2) {
                    let n = spots.len() as u8 + 1;
                    spots.push(Spot {
                        place: place(n),
                        site,
                        device,
                        volume,
                        can_hold: !rng.chance(200),
                        offline_only: false,
                        check_age_ms: rng.between(30, 120) * DAY_MS,
                    });
                    volume += 1;
                }
                device += 1;
            }
        }
        if rng.chance(300) {
            let n = spots.len() as u8 + 1;
            spots.push(Spot {
                place: place(n),
                site: sites,
                device,
                volume,
                can_hold: false,
                offline_only: true,
                check_age_ms: 180 * DAY_MS,
            });
        }
        let check_age_max = spots.iter().map(|spot| spot.check_age_ms).max().unwrap();
        let mut settings = small_settings(1);
        settings.journal_copies_min = rng.between(1, 2);
        settings.copies_target = rng.between(2, 3);
        settings.window_entries_max = rng.between(2, 8);
        settings.queue_slots_max = rng.between(2, 16);
        let (attributes, groups) = draw_declarations(seed, &spots);
        Config {
            seed,
            spots,
            objects: rng.between(4, 16),
            run_ms: rng.between(180, 540) * DAY_MS,
            settle_ms: 2 * check_age_max + 7 * DAY_MS,
            swarm: Swarm::draw(&mut rng),
            settings,
            attributes,
            groups,
        }
    }

    /// A world without faults.
    pub fn calm(seed: u64, spots: Vec<Spot>, objects: u64) -> Config {
        let check_age_max = spots.iter().map(|spot| spot.check_age_ms).max().unwrap();
        Config {
            seed,
            spots,
            objects,
            run_ms: 60 * DAY_MS,
            settle_ms: 2 * check_age_max + 7 * DAY_MS,
            swarm: Swarm::calm(),
            settings: small_settings(1),
            attributes: Vec::new(),
            groups: Vec::new(),
        }
    }
}

/// Media, offline marks and groups of disks for a random world, from a generator of their own,
/// so the draws of the tree, the faults and the person are those of earlier versions.
fn draw_declarations(seed: u64, spots: &[Spot]) -> (Vec<PlaceAttributes>, Vec<DeviceGroup>) {
    let mut rng = Rng::new(seed.wrapping_mul(97).wrapping_add(13));
    let mut attributes = Vec::new();
    for spot in spots {
        let media = *rng.pick(&MediaKind::ALL);
        let offline = rng.chance(150);
        if media.is_known() || offline {
            attributes.push(PlaceAttributes {
                place: spot.place,
                media,
                offline,
            });
        }
    }
    let mut groups = Vec::new();
    if rng.chance(300) {
        let mut by_site: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for spot in spots {
            by_site.entry(spot.site).or_default().insert(spot.device);
        }
        if let Some(devices) = by_site.values().find(|devices| devices.len() >= 2) {
            let mut devices = devices.iter();
            let device = device_id(*devices.next().unwrap());
            let disks = devices.map(|disk| device_id(*disk)).collect();
            let arrangement = *rng.pick(&[
                Arrangement::Striped,
                Arrangement::Mirrored,
                Arrangement::Parity,
                Arrangement::Spanned,
            ]);
            groups.push(DeviceGroup {
                device,
                arrangement,
                disks,
            });
        }
    }
    (attributes, groups)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum FaultKind {
    Corruption,
    HandRemoval,
    LatentError,
    PlaceLoss,
    Away,
    PowerCut,
    HolderRestart,
    CoreCrash,
    ClockJump,
    OldDisk,
    NarrowField,
}

impl FaultKind {
    pub const ALL: [FaultKind; 11] = [
        FaultKind::Corruption,
        FaultKind::HandRemoval,
        FaultKind::LatentError,
        FaultKind::PlaceLoss,
        FaultKind::Away,
        FaultKind::PowerCut,
        FaultKind::HolderRestart,
        FaultKind::CoreCrash,
        FaultKind::ClockJump,
        FaultKind::OldDisk,
        FaultKind::NarrowField,
    ];

    pub fn days(self, swarm: &Swarm) -> u64 {
        match self {
            FaultKind::Corruption => swarm.corruption_days,
            FaultKind::HandRemoval => swarm.hand_removal_days,
            FaultKind::LatentError => swarm.latent_error_days,
            FaultKind::PlaceLoss => swarm.place_loss_days,
            FaultKind::Away => swarm.away_days,
            FaultKind::PowerCut => swarm.power_cut_days,
            FaultKind::HolderRestart => swarm.holder_restart_days,
            FaultKind::CoreCrash => swarm.core_crash_days,
            FaultKind::ClockJump => swarm.clock_jump_days,
            FaultKind::OldDisk => swarm.old_disk_days,
            FaultKind::NarrowField => swarm.narrow_field_days,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            FaultKind::Corruption => "silent corruption",
            FaultKind::HandRemoval => "file removed by hand",
            FaultKind::LatentError => "latent sector error",
            FaultKind::PlaceLoss => "whole place lost",
            FaultKind::Away => "place away",
            FaultKind::PowerCut => "power cut at a place",
            FaultKind::HolderRestart => "holder restart",
            FaultKind::CoreCrash => "engine crash",
            FaultKind::ClockJump => "clock jump",
            FaultKind::OldDisk => "old disk restored",
            FaultKind::NarrowField => "one kind silently cut short",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Happening {
    Execute {
        epoch: u32,
        wish: Wish,
    },
    Deliver {
        epoch: u32,
        wish: WishId,
        answer: WishAnswer,
        doubled: bool,
    },
    Offer(u64),
    Fault(FaultKind),
    Tick,
    Person,
    Reopen,
    Return(usize),
    Replace(usize),
    Snapshot,
    Settle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub steps: u64,
    pub simulated_ms: u64,
    pub digest: u64,
    pub accepted: u64,
    pub faults: BTreeMap<&'static str, u64>,
    pub removals: u64,
    pub checks_of_rebuild: u64,
    pub governance_facts: u64,
    pub disposed: u64,
}

pub struct World {
    pub cfg: Config,
    pub rng: Rng,
    pub settings: Settings,
    pub stores: Vec<Store>,
    pub archive: Option<Archive<StandHash>>,
    pub epoch: u32,
    pub now: u64,
    pub host_offset: u64,
    pub queue: BTreeMap<(u64, u64), Happening>,
    pub seq: u64,
    pub index: Index,
    pub offered: BTreeSet<ObjectId>,
    pub accepted: BTreeSet<ObjectId>,
    pub committed: BTreeSet<(u64, PlaceId)>,
    pub witnessing: Witnessing,
    pub settling: bool,
    pub steps: u64,
    pub digest: u64,
    pub next_tick: Option<u64>,
    pub faults: BTreeMap<&'static str, u64>,
    pub removal_wishes: BTreeMap<WishId, ObjectId>,
    /// Journal appends not yet answered, to know which answers release what.
    pub journal_wishes: BTreeSet<WishId>,
    /// True while the archive takes the answer to a journal append.
    pub journal_answer: bool,
    /// Holds granted, checks asked and answered, approvals: to judge every Remove.
    pub witnessing_record: super::checks::WitnessRecord,
    pub rebuild_checks: u64,
    pub trace: bool,
    /// Removals the world expects a stop for (attack tests).
    pub stops_allowed: bool,
    pub wish_counts: BTreeMap<String, u64>,
    /// Crash the engine right after this step (attack tests).
    pub crash_at: Option<u64>,
    pub next_rebuild_check: u64,
    /// The last things that happened to each object, for failure reports.
    pub object_log: BTreeMap<ObjectId, Vec<String>>,
    /// Governance in the mix: named holds and removals at the end of retention.
    pub governed: super::governing::Governed,
}

impl World {
    pub fn new(cfg: Config) -> World {
        let mut rng = Rng::new(cfg.seed);
        let settings = check(&cfg.settings);
        let mut stores: Vec<Store> = cfg.spots.iter().map(|spot| Store::new(*spot)).collect();
        for store in &mut stores {
            store.rate_ppm = rng.between(999_000, 1_001_000);
            store.clock_offset = rng.below(1 << 40);
            let swarm = &cfg.swarm;
            store.medium = Medium {
                lies_about_flush: rng.chance(swarm.lying_stores),
                flush_fails: swarm.flush_fails,
                torn_writes: swarm.torn_writes,
                misdirected_writes: swarm.misdirected_writes,
                full: swarm.full,
                io_errors: swarm.io_errors,
                narrow_bytes: 0,
            };
        }
        let host_offset = rng.below(1 << 44);
        World {
            cfg,
            rng,
            settings,
            stores,
            archive: None,
            epoch: 1,
            now: 0,
            host_offset,
            queue: BTreeMap::new(),
            seq: 0,
            index: Index::default(),
            offered: BTreeSet::new(),
            accepted: BTreeSet::new(),
            committed: BTreeSet::new(),
            witnessing: Witnessing::default(),
            settling: false,
            steps: 0,
            digest: 0xcbf2_9ce4_8422_2325,
            next_tick: None,
            faults: BTreeMap::new(),
            removal_wishes: BTreeMap::new(),
            journal_wishes: BTreeSet::new(),
            journal_answer: false,
            witnessing_record: super::checks::WitnessRecord::default(),
            rebuild_checks: 0,
            trace: std::env::var("SMRITI_TRACE").is_ok(),
            stops_allowed: false,
            wish_counts: BTreeMap::new(),
            crash_at: None,
            next_rebuild_check: 0,
            object_log: BTreeMap::new(),
            governed: super::governing::Governed::default(),
        }
    }

    pub fn host_now(&self) -> TimeMs {
        TimeMs(self.now + self.host_offset)
    }

    pub fn store_index(&self, place: PlaceId) -> Option<usize> {
        self.stores.iter().position(|store| store.id() == place)
    }

    pub fn at(&mut self, time: u64, happening: Happening) {
        self.seq += 1;
        self.queue.insert((time.max(self.now), self.seq), happening);
    }

    /// Opens the archive, merges, declares the tree and attaches every place.
    pub fn start(&mut self) {
        self.open();
        for command in declarations(&self.cfg.spots) {
            let step = self.step(command);
            assert_eq!(
                step.answer,
                Answer::Taken,
                "seed {}: declaration",
                self.cfg.seed
            );
        }
        let described = self
            .cfg
            .attributes
            .iter()
            .copied()
            .map(Command::DescribePlace);
        let grouped = self.cfg.groups.iter().cloned().map(Command::GroupDevices);
        for command in described.chain(grouped).collect::<Vec<_>>() {
            let step = self.step(command);
            assert_eq!(
                step.answer,
                Answer::Taken,
                "seed {}: attributes",
                self.cfg.seed
            );
        }
        self.attach_all();
    }

    pub fn open(&mut self) {
        let (archive, step) = Archive::open(
            self.settings.clone(),
            StandHash,
            self.host_now(),
            Epoch(self.epoch),
        );
        self.archive = Some(archive);
        self.index = Index::default();
        self.take(step);
        // The pick-up place still holds what was offered and not accepted: offer it again.
        let waiting: Vec<ObjectId> = self.offered.difference(&self.accepted).copied().collect();
        for object in waiting {
            let n = u64::from_le_bytes(object.0[..8].try_into().unwrap());
            self.at(self.now + 1, Happening::Offer(n));
        }
    }

    pub fn attach_all(&mut self) {
        for index in 0..self.stores.len() {
            if self.stores[index].reachable() {
                let (place, holder_boot) = (self.stores[index].id(), self.stores[index].boot);
                self.step(Command::Place(PlaceChange::Attached { place, holder_boot }));
            }
        }
    }

    /// Schedules everything of a random run.
    pub fn schedule(&mut self) {
        for n in 1..=self.cfg.objects {
            let at = self.rng.below(self.cfg.run_ms * 6 / 10);
            self.at(at, Happening::Offer(n));
        }
        for kind in FaultKind::ALL {
            if let Some(at) = Swarm::next_after(&mut self.rng, 0, kind.days(&self.cfg.swarm)) {
                self.at(at, Happening::Fault(kind));
            }
        }
        if let Some(at) = Swarm::next_after(&mut self.rng, 0, self.cfg.swarm.person_days) {
            self.at(at, Happening::Person);
        }
        self.at(20 * DAY_MS, Happening::Snapshot);
        self.at(self.cfg.run_ms, Happening::Settle);
    }

    /// Runs the whole seed and makes the final checks.
    pub fn run(mut self) -> Outcome {
        self.start();
        self.schedule();
        let end = self.cfg.run_ms + self.cfg.settle_ms;
        self.run_until(end);
        self.final_checks();
        if std::env::var("SMRITI_SEED").is_ok() {
            println!("wishes: {:?}", self.wish_counts);
        }
        Outcome {
            steps: self.steps,
            simulated_ms: end,
            digest: self.digest,
            accepted: self.accepted.len() as u64,
            faults: self.faults.clone(),
            removals: self.witnessing.removals.len() as u64,
            governance_facts: self.governed.taken,
            disposed: self.governed.disposed.len() as u64,
            checks_of_rebuild: self.rebuild_checks,
        }
    }

    pub fn run_until(&mut self, end: u64) {
        let mut same_moment = 0_u64;
        while let Some((&(time, seq), _)) = self.queue.iter().next() {
            if time > end {
                break;
            }
            let happening = self.queue.remove(&(time, seq)).unwrap();
            same_moment = if time == self.now { same_moment + 1 } else { 0 };
            assert!(
                same_moment < 100_000,
                "seed {}: stuck at one moment with {happening:?}",
                self.cfg.seed
            );
            self.now = time;
            self.happen(happening);
        }
        self.now = self.now.max(end);
    }

    fn happen(&mut self, happening: Happening) {
        match happening {
            Happening::Execute { epoch, wish } => self.execute(epoch, &wish),
            Happening::Deliver {
                epoch,
                wish,
                answer,
                doubled,
            } => self.deliver(epoch, wish, answer, doubled),
            Happening::Offer(n) => self.offer(n),
            Happening::Fault(kind) => {
                if !self.settling {
                    self.fault(kind);
                    self.check_nothing_lost(kind.name());
                    let days = kind.days(&self.cfg.swarm);
                    if let Some(at) = Swarm::next_after(&mut self.rng, self.now, days) {
                        self.at(at, Happening::Fault(kind));
                    }
                }
            }
            Happening::Tick => {
                if self.next_tick == Some(self.now) && self.archive.is_some() {
                    self.next_tick = None;
                    self.step(Command::Tick);
                }
            }
            Happening::Person => {
                if !self.settling {
                    self.person();
                    let days = self.cfg.swarm.person_days;
                    if let Some(at) = Swarm::next_after(&mut self.rng, self.now, days) {
                        self.at(at, Happening::Person);
                    }
                }
            }
            Happening::Reopen => {
                if self.archive.is_none() {
                    self.open();
                }
            }
            Happening::Return(index) => self.come_back(index),
            Happening::Replace(index) => {
                self.stores[index].lost = false;
                self.come_back(index);
            }
            Happening::Snapshot => {
                if !self.settling {
                    let index = self.rng.below(self.stores.len() as u64) as usize;
                    let store = &mut self.stores[index];
                    if !store.lost {
                        store.snapshot = Some((store.files.clone(), store.journal.clone()));
                    }
                    let at = self.now + self.rng.between(10, 60) * DAY_MS;
                    self.at(at, Happening::Snapshot);
                }
            }
            Happening::Settle => self.settle(),
        }
    }

    pub fn come_back(&mut self, index: usize) {
        let store = &mut self.stores[index];
        if store.lost {
            return;
        }
        store.attached = true;
        let (place, holder_boot) = (store.id(), store.boot);
        if self.archive.is_some() {
            self.step(Command::Place(PlaceChange::Attached { place, holder_boot }));
        }
    }

    /// The calm end: every place back, every medium sound, no more faults.
    fn settle(&mut self) {
        self.settling = true;
        for index in 0..self.stores.len() {
            let store = &mut self.stores[index];
            store.medium = Medium::default();
            if store.lost {
                store.lost = false;
                store.boot += 1;
            }
            store.attached = true;
        }
        if self.archive.is_none() {
            self.open();
        } else {
            self.attach_all();
        }
        for n in 1..=self.cfg.objects {
            if self.offered.contains(&object(n)) && !self.accepted.contains(&object(n)) {
                self.at(self.now + DAY_MS, Happening::Offer(n));
            }
        }
    }

    pub fn offer(&mut self, n: u64) {
        let id = object(n);
        if self.accepted.contains(&id) {
            return;
        }
        self.offered.insert(id);
        if self.archive.is_none() {
            self.at(self.now + DAY_MS / 4, Happening::Offer(n));
            return;
        }
        let mut offer = incoming(n);
        if n.is_multiple_of(5) {
            offer.derived_from = Some(object(n - 1));
        }
        let step = self.step(Command::Accept(offer));
        if matches!(step.answer, Answer::Refused(_)) {
            self.at(self.now + DAY_MS / 4, Happening::Offer(n));
            return;
        }
        // Labels set at the offer: opaque to the core, journaled, folded by the index.
        if self.archive.is_none() {
            return;
        }
        let set = vec![Label {
            key: "batch".to_owned(),
            value: format!("b{}", n % 3),
        }];
        let unset = Vec::new();
        self.step(Command::Label(LabelChange {
            object: id,
            set,
            unset,
        }));
    }

    /// A person's decision about a random accepted object.
    fn person(&mut self) {
        if self.archive.is_none() || self.accepted.is_empty() {
            return;
        }
        let objects: Vec<ObjectId> = self.accepted.iter().copied().collect();
        let object = *self.rng.pick(&objects);
        let roll = self.rng.below(100);
        let decision = if roll < 8 {
            Decision::Hold { object }
        } else if roll < 20 {
            Decision::Release { object }
        } else if roll < 35 {
            Decision::Link {
                object,
                derived_from: Some(super::setup::object(0)),
            }
        } else if roll < 42 {
            Decision::Withdraw { object }
        } else if roll < 47 {
            self.correct(object, &objects);
            return;
        } else if roll < 52 {
            self.govern_randomly(object);
            return;
        } else {
            let Some(record) = self.index.objects.get(&object) else {
                return;
            };
            let places: Vec<PlaceId> = record
                .copies
                .iter()
                .filter(|copy| matches!(copy.state, CopyState::Verified { .. }))
                .map(|copy| copy.place)
                .filter(|place| {
                    self.store_index(*place)
                        .is_some_and(|index| !self.stores[index].spot.offline_only)
                })
                .collect();
            if places.is_empty() {
                return;
            }
            // Now and then a person approves removing a copy that an open removal counts on
            // as its journaled witness: the crossing the archive must refuse until that
            // removal ends (the copy count after every removal judges it).
            let witnessed: Vec<PlaceId> = record
                .witnesses
                .iter()
                .map(|(witness, _)| *witness)
                .filter(|witness| places.contains(witness))
                .collect();
            let place = if !witnessed.is_empty() && self.rng.chance(500) {
                *self.faults.entry("approval of a witness copy").or_insert(0) += 1;
                *self.rng.pick(&witnessed)
            } else {
                *self.rng.pick(&places)
            };
            Decision::ApproveRemoval { object, place }
        };
        if let Decision::ApproveRemoval { object, place } = decision {
            self.witnessing_record
                .approved
                .insert((object, place), self.now);
        }
        self.step(Command::Decide(decision));
    }

    /// A person's correction: `object` is superseded by another current object, as the
    /// engine's door allows (both current by the index).
    fn correct(&mut self, object: ObjectId, objects: &[ObjectId]) {
        let by = *self.rng.pick(objects);
        let current = |id: &ObjectId| self.index.objects.get(id).is_some_and(|r| r.is_current());
        if by == object || !current(&object) || !current(&by) {
            return;
        }
        self.note(object, format!("corrected by {by:?}"));
        self.step(Command::Correct(Correction {
            retired: object,
            by,
            who: "keeper".to_owned(),
            why: "a better reading".to_owned(),
        }));
    }

    /// One command into the archive, at the host's moment (now and then an old one).
    pub fn step(&mut self, command: Command) -> Step {
        if let Command::Accept(offer) = &command {
            self.note(offer.object, "offered".to_owned());
        }
        let mut at = self.host_now();
        if self.rng.chance(self.cfg.swarm.stale_moment) {
            at = TimeMs(at.0.saturating_sub(self.rng.below(DAY_MS)));
        }
        if self.trace {
            println!("{:>14} {command:?}", self.now);
        }
        let step = self
            .archive
            .as_mut()
            .expect("archive open")
            .step(at, &command);
        if self.trace {
            println!("{:>14}   -> {step:?}", self.now);
        }
        self.take(step.clone());
        step
    }

    /// Everything a step gave: the index folds it, the checks read it, wishes are scheduled.
    pub fn take(&mut self, step: Step) {
        self.steps += 1;
        for event in &step.events {
            let mut out = Encoder::new();
            event.encode(&mut out);
            self.digest = fnv1a(&[self.digest.to_le_bytes().as_slice(), out.bytes()].concat());
        }
        self.index.take_step(&step);
        self.check_step(&step);
        for event in &step.events {
            self.note_event(&event.kind);
        }
        for wish in &step.wishes {
            if let WishKind::Remove { place, object, .. } = wish.kind {
                self.check_removal_rests_on_durable_facts(object, place);
                self.check_witnesses_checked_after_their_holds(object, place);
            }
        }
        for wish in step.wishes.clone() {
            self.schedule_wish(wish);
        }
        if self.crash_at == Some(self.steps) && self.archive.is_some() {
            self.crash();
            return;
        }
        if let Some(deadline) = step.next_deadline {
            let at = deadline.0.saturating_sub(self.host_offset).max(self.now);
            if self
                .next_tick
                .is_none_or(|tick| at < tick || tick < self.now)
            {
                self.next_tick = Some(at);
                self.at(at, Happening::Tick);
            }
        }
    }

    /// Keeps a line about `object`, the last 30 only.
    pub fn note(&mut self, object: ObjectId, line: String) {
        let lines = self.object_log.entry(object).or_default();
        lines.push(format!("{} {line}", self.now));
        if lines.len() > 30 {
            lines.remove(0);
        }
    }

    fn note_event(&mut self, kind: &EventKind) {
        let about = match kind {
            EventKind::Receipt { object, .. }
            | EventKind::AlreadyAccepted { object }
            | EventKind::NotAccepted { object } => Some(*object),
            _ => None,
        };
        if let Some(object) = about {
            self.note(object, format!("{kind:?}"));
        }
        match kind {
            EventKind::Receipt { object, first, .. } => {
                if *first {
                    self.accepted.insert(*object);
                }
            }
            EventKind::AlreadyAccepted { object } => {
                self.accepted.insert(*object);
            }
            EventKind::NotAccepted { object } => {
                let n = u64::from_le_bytes(object.0[..8].try_into().unwrap());
                self.at(self.now + DAY_MS / 2, Happening::Offer(n));
            }
            EventKind::Committed { number, .. } => {
                let writer = self.archive.as_ref().unwrap().writer();
                self.committed.insert((number.0, writer));
            }
            EventKind::Replayed { number, writer, .. } => {
                self.committed.insert((number.0, *writer));
            }
            EventKind::Stopped(stop) => {
                assert!(
                    self.stops_allowed,
                    "seed {}: unexpected stop {stop:?}",
                    self.cfg.seed
                );
            }
            _ => {}
        }
    }

    fn schedule_wish(&mut self, wish: Wish) {
        let epoch = self.epoch;
        if let Some(object) = wish_object(&wish.kind) {
            let kind = format!("{:?}", wish.kind);
            self.note(object, kind.chars().take(80).collect());
        }
        let name = format!("{:?}", wish.kind);
        let name = name.split([' ', '{', '(']).next().unwrap_or("").to_owned();
        *self.wish_counts.entry(name).or_insert(0) += 1;
        if matches!(wish.kind, WishKind::AppendJournal { .. }) {
            self.journal_wishes.insert(wish.id);
        }
        self.witnessing_record.asked(&wish, self.now);
        match &wish.kind {
            WishKind::Forget { wish: forgotten } => {
                self.removal_wishes.remove(forgotten);
            }
            WishKind::ReadJournals => self.read_journals(wish.id),
            WishKind::Scan { .. } | WishKind::Fetch { .. } => {
                let at = self.now + self.rng.between(1, 20);
                self.at(at, Happening::Execute { epoch, wish });
            }
            kind => {
                let place = kind.place().unwrap();
                if let WishKind::Remove { object, .. } = kind {
                    self.check_named_holds(*object);
                    self.removal_wishes.insert(wish.id, *object);
                }
                let index = self.store_index(place).expect("known place");
                let latency = if self.rng.chance(50) {
                    self.rng.between(1_000, 40_000)
                } else {
                    self.rng.between(1, 300)
                };
                if !self.stores[index].reachable() {
                    if self.rng.chance(500) {
                        let answer = WishAnswer::Failed(WishFailure::Unreachable);
                        let deliver = Happening::Deliver {
                            epoch,
                            wish: wish.id,
                            answer,
                            doubled: false,
                        };
                        self.at(self.now + latency, deliver);
                    }
                    return;
                }
                self.at(self.now + latency, Happening::Execute { epoch, wish });
            }
        }
    }

    /// Carries out a wish when its moment comes; after a crash, half the time the world still
    /// does it and nobody hears the answer.
    fn execute(&mut self, epoch: u32, wish: &Wish) {
        if epoch != self.epoch || self.archive.is_none() {
            if self.rng.chance(500) {
                let _unheard = self.carry_out(wish);
            }
            self.removal_wishes.remove(&wish.id);
            return;
        }
        let Some(answer) = self.carry_out(wish) else {
            return;
        };
        self.check_nothing_lost(&format!("{:?}", wish.kind));
        self.removal_wishes.remove(&wish.id);
        if self.rng.chance(self.cfg.swarm.answer_lost) {
            return;
        }
        self.deliver(epoch, wish.id, answer.clone(), false);
        if self.rng.chance(self.cfg.swarm.answer_doubled) {
            let at = self.now + self.rng.between(0, 5_000);
            let deliver = Happening::Deliver {
                epoch,
                wish: wish.id,
                answer,
                doubled: true,
            };
            self.at(at, deliver);
        }
    }

    fn deliver(&mut self, epoch: u32, wish: WishId, answer: WishAnswer, doubled: bool) {
        if epoch != self.epoch || self.archive.is_none() {
            return;
        }
        self.journal_answer = self.journal_wishes.remove(&wish);
        self.witnessing_record.answered(wish, &answer, self.now);
        let step = self.step(Command::Answer { wish, answer });
        self.journal_answer = false;
        if doubled {
            assert_eq!(
                step.answer,
                Answer::Refused(Refused::UnknownWish),
                "seed {}: an answer sent twice counts once",
                self.cfg.seed
            );
        }
    }

    /// The journal records of every place at hand, by (number, writer), with every reading.
    pub fn journal_rounds(&self) -> Vec<MergeInput> {
        let mut rounds: BTreeMap<(u64, PlaceId), Vec<Candidate>> = BTreeMap::new();
        for store in self.stores.iter().filter(|store| !store.lost) {
            for record in store.journal.values() {
                if let Some(key) = header_key(&record.bytes) {
                    rounds.entry(key).or_default().push(Candidate {
                        place: store.id(),
                        bytes: record.bytes.clone(),
                    });
                }
            }
        }
        rounds
            .into_iter()
            .map(|((number, writer), candidates)| MergeInput::Round {
                number: RecordNo(number),
                writer,
                candidates,
            })
            .collect()
    }

    /// The edge reads every journal at hand and sends it in rounds, then attaches the places.
    fn read_journals(&mut self, wish: WishId) {
        let epoch = self.epoch;
        self.at(
            self.now,
            Happening::Deliver {
                epoch,
                wish,
                answer: WishAnswer::Done,
                doubled: false,
            },
        );
        for round in self.journal_rounds() {
            self.step(Command::Merge(round));
        }
        self.step(Command::Merge(MergeInput::End));
        if self
            .archive
            .as_ref()
            .is_some_and(|archive| archive.is_running())
        {
            self.attach_all();
        }
    }

    pub fn crash(&mut self) {
        self.archive = None;
        self.epoch += 1;
        self.next_tick = None;
        let at = self.now + self.rng.between(1_000, 600_000);
        self.at(at, Happening::Reopen);
    }
}

impl World {
    /// Every accepted object has an intact copy somewhere, after `what`.
    pub fn check_nothing_lost(&self, what: &str) {
        // Objects removed at the end of their retention are gone by decision, not lost.
        let kept_ones = self
            .accepted
            .iter()
            .filter(|object| !self.governed.disposed.contains(object));
        for object in kept_ones {
            let kept = self
                .stores
                .iter()
                .any(|store| !store.lost && store.intact(*object));
            assert!(kept, "seed {}: {object:?} lost after {what}", self.cfg.seed);
        }
    }
}

/// The object a wish is about, if one.
fn wish_object(kind: &WishKind) -> Option<ObjectId> {
    match kind {
        WishKind::WriteTemp { object, .. }
        | WishKind::Publish { object, .. }
        | WishKind::SyncFolder { object, .. }
        | WishKind::ReadBack { object, .. }
        | WishKind::Check { object, .. }
        | WishKind::SetAside { object, .. }
        | WishKind::Hold { object, .. }
        | WishKind::Remove { object, .. }
        | WishKind::Fetch { object } => Some(*object),
        _ => None,
    }
}

/// The (number, writer) a record's bytes claim, read from its first fields only, so a torn or
/// edited record is still sent to the core with its round.
pub fn header_key(bytes: &[u8]) -> Option<(u64, PlaceId)> {
    let mut input = Decoder::new(bytes);
    input.version().ok()?;
    let number = RecordNo::decode(&mut input).ok()?;
    let writer = PlaceId::decode(&mut input).ok()?;
    Some((number.0, writer))
}
