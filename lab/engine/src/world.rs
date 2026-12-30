//! The lab's world: four places in two houses, the real archive, and one ordered queue of
//! moments. It is built like the simulator's world (crates/smriti-core/tests/support/world.rs)
//! and uses the simulator's own places and index, but nothing happens at random: every fault
//! is the visitor's. The archive decides everything; this file only carries out its wishes.

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;

use crate::notes::{Note, Record};
use crate::support::index::Index;
use crate::support::rng::Rng;
use crate::support::setup::{DAY_MS, Spot, StandHash, declarations, incoming, object, writer};
use crate::support::store::Store;

/// One year of 365 days.
pub const YEAR_MS: u64 = 365 * DAY_MS;
/// The engine's moment when the lab starts; any nonzero moment would do.
const HOST_START: u64 = 1_000_000;
/// The number of keepsakes the lab knows.
pub const KEEPSAKES: u64 = 6;
/// How long a dead disk stays dead before a new one is fitted, if the visitor does not.
pub const REPLACE_AFTER_MS: u64 = 21 * DAY_MS;
/// How long a flooded house takes to dry out and be fitted again.
pub const DRY_OUT_MS: u64 = 45 * DAY_MS;
/// How many notes and records are kept for the page.
const NOTES_MAX: usize = 400;
const RECORDS_MAX: usize = 48;

/// Something that happens at a moment.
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
    },
    Tick,
    Reopen,
    Replace(usize),
    Offer(u64),
    NewYear,
}

/// The places: two folders on the house computer's one disk, the small box in the hall, and
/// the disk in a drawer at the flat across town.
pub fn spots() -> Vec<Spot> {
    let spot = |n: u8, site, device, volume, days: u64| Spot {
        place: crate::support::setup::place(n),
        site,
        device,
        volume,
        can_hold: true,
        offline_only: false,
        check_age_ms: days * DAY_MS,
    };
    vec![
        spot(1, 0, 0, 0, 30),
        spot(2, 0, 0, 1, 30),
        spot(3, 0, 1, 2, 45),
        spot(4, 1, 2, 3, 90),
    ]
}

/// The settings the lab runs with, counting at `level`.
pub fn settings_for(level: DomainLevel) -> SettingsDraft {
    let mut draft = SettingsDraft::new(writer(1));
    draft.window_entries_max = 16;
    draft.queue_slots_max = 32;
    draft.incoming_slots_max = 16;
    draft.places_max = 8;
    draft.domain_nodes_max = 32;
    draft.journal_batch_facts_max = 16;
    draft.journal_copies_min = 2;
    draft.scan_batch_max = 8;
    draft.wish_deadline_ms = 30_000;
    draft.hold_ms = 600_000;
    draft.hold_margin_ms = 60_000;
    draft.check_lead_ms = DAY_MS;
    draft.scan_idle_ms = 6 * 3_600_000;
    draft.count_level = level;
    draft.copies_target = match level {
        DomainLevel::Site => 2,
        DomainLevel::Device | DomainLevel::Volume => 3,
    };
    draft
}

pub struct World {
    pub rng: Rng,
    pub draft: SettingsDraft,
    pub stores: Vec<Store>,
    pub archive: Option<Archive<StandHash>>,
    pub epoch: u32,
    pub now: u64,
    pub queue: BTreeMap<(u64, u64), Happening>,
    pub seq: u64,
    pub index: Index,
    pub offered: BTreeSet<u64>,
    pub receipted: BTreeSet<u64>,
    pub next_tick: Option<u64>,
    /// Notes for the page, oldest first, numbered.
    pub notes: Vec<Note>,
    pub note_seq: u64,
    pub records: Vec<Record>,
    pub steps: u64,
    pub wishes: u64,
    /// The images of every place taken at the last New Year: files and journal.
    pub images: Vec<Option<Store>>,
    pub images_year: u64,
    /// When each lost place is fitted again.
    pub replace_at: BTreeMap<usize, u64>,
    /// Faults by name, as the visitor dealt them.
    pub faults: BTreeMap<&'static str, u64>,
    /// The keepsake each temporary file holds, by the wish that wrote it.
    pub temps: BTreeMap<WishId, u64>,
}

impl World {
    /// Opens the archive, declares the places and attaches them.
    pub fn new(seed: u64) -> World {
        let stores: Vec<Store> = spots().into_iter().map(Store::new).collect();
        let count = stores.len();
        let mut world = World {
            rng: Rng::new(seed),
            draft: settings_for(DomainLevel::Device),
            stores,
            archive: None,
            epoch: 1,
            now: 0,
            queue: BTreeMap::new(),
            seq: 0,
            index: Index::default(),
            offered: BTreeSet::new(),
            receipted: BTreeSet::new(),
            next_tick: None,
            notes: Vec::new(),
            note_seq: 0,
            records: Vec::new(),
            steps: 0,
            wishes: 0,
            images: vec![None; count],
            images_year: 0,
            replace_at: BTreeMap::new(),
            faults: BTreeMap::new(),
            temps: BTreeMap::new(),
        };
        world.open();
        for command in declarations(&spots()) {
            let _taken = world.step(command);
        }
        world.attach_all();
        world.take_images();
        world.at(YEAR_MS, Happening::NewYear);
        world
    }

    pub fn host_now(&self) -> TimeMs {
        TimeMs(self.now.saturating_add(HOST_START))
    }

    pub fn at(&mut self, time: u64, happening: Happening) {
        self.seq = self.seq.wrapping_add(1);
        let _old = self.queue.insert((time.max(self.now), self.seq), happening);
    }

    pub fn note(&mut self, note: Note) {
        self.note_seq = self.note_seq.wrapping_add(1);
        self.notes.push(note.numbered(self.note_seq, self.now));
        if self.notes.len() > NOTES_MAX {
            let _gone = self.notes.remove(0);
        }
    }

    pub fn store_index(&self, place: PlaceId) -> Option<usize> {
        self.stores.iter().position(|store| store.id() == place)
    }

    /// Runs every happening up to `end`.
    pub fn run_until(&mut self, end: u64) {
        let mut same_moment = 0_u32;
        while let Some((&(time, seq), _)) = self.queue.iter().next() {
            if time > end {
                break;
            }
            let Some(happening) = self.queue.remove(&(time, seq)) else {
                break;
            };
            same_moment = if time == self.now {
                same_moment.saturating_add(1)
            } else {
                0
            };
            if same_moment > 20_000 {
                break;
            }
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
            } => self.deliver(epoch, wish, answer),
            Happening::Tick => {
                if self.next_tick == Some(self.now) && self.archive.is_some() {
                    self.next_tick = None;
                    let _ticked = self.step(Command::Tick);
                }
            }
            Happening::Reopen => {
                if self.archive.is_none() {
                    self.open();
                }
            }
            Happening::Replace(index) => {
                if self.replace_at.get(&index) == Some(&self.now) {
                    self.replace(index);
                }
            }
            Happening::Offer(n) => self.offer(n),
            Happening::NewYear => {
                self.take_images();
                self.at(self.now.saturating_add(YEAR_MS), Happening::NewYear);
            }
        }
    }

    /// Every place that is not lost is imaged, as a careful family does each New Year.
    pub fn take_images(&mut self) {
        for (index, store) in self.stores.iter().enumerate() {
            if !store.lost
                && let Some(image) = self.images.get_mut(index)
            {
                *image = Some(store.clone());
            }
        }
        self.images_year = self.now / YEAR_MS;
    }

    pub fn open(&mut self) {
        let Ok(settings) = Settings::check(&self.draft) else {
            return;
        };
        let (archive, step) =
            Archive::open(settings, StandHash, self.host_now(), Epoch(self.epoch));
        self.archive = Some(archive);
        self.index = Index::default();
        self.take(&step);
        let waiting: Vec<u64> = self.offered.difference(&self.receipted).copied().collect();
        for n in waiting {
            self.at(self.now.saturating_add(1), Happening::Offer(n));
        }
    }

    pub fn attach_all(&mut self) {
        for index in 0..self.stores.len() {
            self.tell_attached(index);
        }
    }

    pub fn tell_attached(&mut self, index: usize) {
        let Some(store) = self.stores.get(index) else {
            return;
        };
        let (place, holder_boot) = (store.id(), store.boot);
        if store.reachable() && self.archive.is_some() {
            let _told = self.step(Command::Place(PlaceChange::Attached { place, holder_boot }));
        }
    }

    pub fn tell_away(&mut self, index: usize) {
        let Some(store) = self.stores.get(index) else {
            return;
        };
        let place = store.id();
        if self.archive.is_some() {
            let _told = self.step(Command::Place(PlaceChange::Away { place }));
        }
    }

    /// Offers keepsake `n`: its bytes wait at the pick-up place until a receipt.
    pub fn offer(&mut self, n: u64) {
        if self.receipted.contains(&n) || n == 0 || n > KEEPSAKES {
            return;
        }
        let _new = self.offered.insert(n);
        if self.archive.is_none() {
            self.at(self.now.saturating_add(DAY_MS / 4), Happening::Offer(n));
            return;
        }
        let step = self.step(Command::Accept(incoming(n)));
        if let Answer::Refused(_) = step.answer {
            self.at(self.now.saturating_add(DAY_MS / 4), Happening::Offer(n));
        }
    }

    /// One command into the archive at the engine's moment.
    pub fn step(&mut self, command: Command) -> Step {
        let at = self.host_now();
        let Some(archive) = self.archive.as_mut() else {
            return Step::new(Answer::Refused(Refused::NotOpen));
        };
        let step = archive.step(at, &command);
        self.take(&step);
        step
    }

    /// Everything a step gave: the index folds it, the page hears of it, wishes are scheduled.
    pub fn take(&mut self, step: &Step) {
        self.steps = self.steps.wrapping_add(1);
        self.index.take_step(step);
        for event in &step.events {
            self.hear(&event.kind);
        }
        for wish in step.wishes.clone() {
            self.schedule_wish(wish);
        }
        if let Some(deadline) = step.next_deadline {
            let at = deadline.0.saturating_sub(HOST_START).max(self.now);
            if self
                .next_tick
                .is_none_or(|tick| at < tick || tick < self.now)
            {
                self.next_tick = Some(at);
                self.at(at, Happening::Tick);
            }
        }
    }

    fn hear(&mut self, kind: &EventKind) {
        match kind {
            EventKind::Committed { number, facts, .. } => self.committed(number.0, facts),
            EventKind::Replayed { .. } => self.note(Note::new("replayed")),
            EventKind::Receipt {
                object,
                place,
                first,
            } => {
                let n = keepsake_of(*object);
                if *first && n > 0 {
                    let _new = self.receipted.insert(n);
                    let place = self.store_index(*place);
                    self.note(Note::new("receipt").keepsake(n).at_place(place));
                }
            }
            EventKind::AlreadyAccepted { object } => {
                let n = keepsake_of(*object);
                let _new = self.receipted.insert(n);
            }
            EventKind::NotAccepted { object } => {
                let n = keepsake_of(*object);
                self.note(Note::new("not-accepted").keepsake(n));
                self.at(self.now.saturating_add(DAY_MS / 8), Happening::Offer(n));
            }
            EventKind::Opened { .. } => self.note(Note::new("opened")),
            EventKind::Stopped(_) => self.note(Note::new("stopped")),
            EventKind::Resumed { .. }
            | EventKind::RemovalLate { .. }
            | EventKind::Compared { .. } => {}
        }
    }

    fn committed(&mut self, number: u64, facts: &[Fact]) {
        let mut record = Record::new(number, self.now);
        for fact in facts {
            if let Some(note) = self.fact_note(fact) {
                record.facts.push(note.clone());
                self.note(note);
            }
        }
        self.records.push(record);
        if self.records.len() > RECORDS_MAX {
            let _gone = self.records.remove(0);
        }
    }

    fn fact_note(&self, fact: &Fact) -> Option<Note> {
        let place = |id: &PlaceId| self.store_index(*id);
        let note = match fact {
            Fact::Accepted { object, .. } => Note::new("accepted").keepsake(keepsake_of(*object)),
            Fact::Stored {
                object, place: at, ..
            } => Note::new("stored")
                .keepsake(keepsake_of(*object))
                .at_place(place(at)),
            Fact::Checked {
                object,
                place: at,
                outcome,
                ..
            } => {
                let kind = match outcome {
                    CheckOutcome::Intact => "checked",
                    CheckOutcome::Damaged => "found-damaged",
                    CheckOutcome::Missing => "found-missing",
                };
                Note::new(kind)
                    .keepsake(keepsake_of(*object))
                    .at_place(place(at))
            }
            Fact::SetAside { object, place: at } => Note::new("set-aside")
                .keepsake(keepsake_of(*object))
                .at_place(place(at)),
            Fact::RemovalApproved { object, place: at } => Note::new("approved")
                .keepsake(keepsake_of(*object))
                .at_place(place(at)),
            Fact::Witnessed {
                object,
                witness,
                removal,
            } => Note::new("witnessed")
                .keepsake(keepsake_of(*object))
                .at_place(place(removal))
                .coming_from(place(witness)),
            Fact::Removed { object, place: at } => Note::new("removed")
                .keepsake(keepsake_of(*object))
                .at_place(place(at)),
            Fact::DomainDeclared(_) => Note::new("declared-domain"),
            Fact::PlaceDeclared(declared) => {
                Note::new("declared-place").at_place(place(&declared.place))
            }
            _ => return None,
        };
        Some(note)
    }

    fn schedule_wish(&mut self, wish: Wish) {
        let epoch = self.epoch;
        self.wishes = self.wishes.wrapping_add(1);
        match &wish.kind {
            WishKind::Forget { .. } => {}
            WishKind::ReadJournals => self.read_journals(wish.id),
            WishKind::Scan { .. } | WishKind::Fetch { .. } => {
                let at = self.now.saturating_add(self.rng.between(1, 20));
                self.at(at, Happening::Execute { epoch, wish });
            }
            _ => {
                let latency = self.rng.between(40, 900);
                let at = self.now.saturating_add(latency);
                self.at(at, Happening::Execute { epoch, wish });
            }
        }
    }

    fn execute(&mut self, epoch: u32, wish: &Wish) {
        if epoch != self.epoch || self.archive.is_none() {
            return;
        }
        self.note_wish(wish);
        if let Some(answer) = self.carry_out(wish) {
            self.deliver(epoch, wish.id, answer);
        }
    }

    /// The page hears of the work the archive asked for: each step of a safe write, copies
    /// moving, checks, holds and removals.
    fn note_wish(&mut self, wish: &Wish) {
        let place = wish.kind.place().and_then(|id| self.store_index(id));
        let note = match &wish.kind {
            WishKind::WriteTemp { object, source, .. } => {
                let from = match source {
                    Source::Incoming => None,
                    Source::Place(from) => self.store_index(*from),
                };
                let n = keepsake_of(*object);
                let _old = self.temps.insert(wish.id, n);
                Note::new("writing").keepsake(n).coming_from(from)
            }
            WishKind::SyncFile { temp, .. } => {
                Note::new("flushing").keepsake(self.temps.get(temp).copied().unwrap_or(0))
            }
            WishKind::Publish { object, temp, .. } => {
                let _gone = self.temps.remove(temp);
                Note::new("publishing").keepsake(keepsake_of(*object))
            }
            WishKind::SyncFolder { object, .. } => {
                Note::new("flushing-folder").keepsake(keepsake_of(*object))
            }
            WishKind::ReadBack { object, .. } => {
                Note::new("reading-back").keepsake(keepsake_of(*object))
            }
            WishKind::Check { object, .. } => Note::new("checking").keepsake(keepsake_of(*object)),
            WishKind::Hold { object, .. } => Note::new("holding").keepsake(keepsake_of(*object)),
            WishKind::Remove { object, .. } => Note::new("removing").keepsake(keepsake_of(*object)),
            _ => return,
        };
        self.note(note.at_place(place));
    }

    fn deliver(&mut self, epoch: u32, wish: WishId, answer: WishAnswer) {
        if epoch != self.epoch || self.archive.is_none() {
            return;
        }
        let _answered = self.step(Command::Answer { wish, answer });
    }

    /// The journal records of every place at hand, by (number, writer), with every reading.
    fn journal_rounds(&self) -> Vec<MergeInput> {
        let mut rounds: BTreeMap<(u64, PlaceId), Vec<Candidate>> = BTreeMap::new();
        for store in self.stores.iter().filter(|store| store.reachable()) {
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
        let answer = WishAnswer::Done;
        self.at(
            self.now,
            Happening::Deliver {
                epoch,
                wish,
                answer,
            },
        );
        for round in self.journal_rounds() {
            let _merged = self.step(Command::Merge(round));
        }
        let _ended = self.step(Command::Merge(MergeInput::End));
        if self.archive.as_ref().is_some_and(Archive::is_running) {
            self.attach_all();
        }
    }

    /// The engine stops dead; it starts again from the journals in a moment.
    pub fn crash(&mut self, restart_in_ms: u64) {
        self.archive = None;
        self.epoch = self.epoch.wrapping_add(1);
        self.next_tick = None;
        self.at(self.now.saturating_add(restart_in_ms), Happening::Reopen);
    }

    /// A new, empty disk is fitted where a lost place was, with every folder it held.
    pub fn replace(&mut self, index: usize) {
        let Some(device) = self.stores.get(index).map(|store| store.spot.device) else {
            return;
        };
        let fitted: Vec<usize> = (0..self.stores.len())
            .filter(|i| {
                self.stores
                    .get(*i)
                    .is_some_and(|s| s.spot.device == device && s.lost)
            })
            .collect();
        for one in fitted {
            self.fit(one);
        }
    }

    fn fit(&mut self, index: usize) {
        let _gone = self.replace_at.remove(&index);
        let Some(store) = self.stores.get_mut(index) else {
            return;
        };
        store.lost = false;
        store.attached = true;
        store.boot = store.boot.wrapping_add(1);
        let place = store.id();
        self.note(Note::new("fitted").at_place(Some(index)));
        self.tell_attached(index);
        let _asked = self.step(Command::CheckPlace(place));
    }

    /// The ground truth: how many places hold keepsake `n` whole and readable.
    pub fn intact_copies(&self, n: u64) -> usize {
        let id = object(n);
        self.stores
            .iter()
            .filter(|store| !store.lost && store.intact(id))
            .count()
    }

    /// The archive's own counting level and target.
    pub fn level(&self) -> DomainLevel {
        self.draft.count_level
    }
}

/// The keepsake number of an object id the lab made; 0 for anything else.
pub fn keepsake_of(id: ObjectId) -> u64 {
    (1..=KEEPSAKES).find(|n| object(*n) == id).unwrap_or(0)
}

/// The (number, writer) a record's bytes claim, read from its first fields only.
pub fn header_key(bytes: &[u8]) -> Option<(u64, PlaceId)> {
    let mut input = Decoder::new(bytes);
    input.version().ok()?;
    let number = RecordNo::decode(&mut input).ok()?;
    let writer = PlaceId::decode(&mut input).ok()?;
    Some((number.0, writer))
}
