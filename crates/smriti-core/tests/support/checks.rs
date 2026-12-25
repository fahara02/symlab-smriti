//! The checks every step of the simulator must pass, one or more per guarantee, and the final
//! checks after the calm end. A failure names the seed.

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;

use super::index::Index;
use super::setup::{StandHash, grouped_device};
use super::world::World;

impl World {
    /// Checks after every step.
    pub fn check_step(&mut self, step: &Step) {
        let seed = self.cfg.seed;
        // Guarantees 11 and 14: nothing throws, no internal fault.
        assert!(
            !matches!(step.answer, Answer::Fault(_)),
            "seed {seed}: internal fault {:?}",
            step.answer
        );
        for event in &step.events {
            self.check_event(&event.kind);
        }
        let Some(archive) = self.archive.as_ref() else {
            return;
        };
        if !archive.is_running() {
            return;
        }
        // Guarantee 1: every accepted object has its entry (unless a test cut the journal).
        for object in self.accepted.iter().filter(|_| !self.stops_allowed) {
            assert!(
                self.index.objects.contains_key(object),
                "seed {seed}: accepted {object:?} has no entry"
            );
        }
        self.check_bounds();
        if self.steps.is_multiple_of(97) {
            self.check_counts();
        }
        if self.now >= self.next_rebuild_check && !self.stops_allowed {
            self.next_rebuild_check = self.now + 30 * super::setup::DAY_MS;
            self.check_rebuild();
        }
    }

    fn check_event(&self, kind: &EventKind) {
        let seed = self.cfg.seed;
        match kind {
            // Guarantee 2: a receipt only for a copy written by the whole recipe.
            EventKind::Receipt { object, place, .. } => assert!(
                self.witnessing.proven.contains(&(*place, *object)),
                "seed {seed}: receipt for {object:?} at {place:?} before the recipe ended"
            ),
            EventKind::Committed { facts, .. } => {
                for fact in facts {
                    // Guarantee 1: away is never missing.
                    if let Fact::Checked {
                        object,
                        place,
                        outcome: CheckOutcome::Missing,
                        ..
                    } = fact
                    {
                        assert!(
                            self.witnessing.said_missing.contains(&(*place, *object)),
                            "seed {seed}: {object:?} at {place:?} marked missing unasked"
                        );
                    }
                    // Guarantee 3: bytes go only by a removal the place carried out.
                    if let Fact::Removed { object, place } = fact {
                        assert!(
                            self.witnessing
                                .removals
                                .iter()
                                .any(|(at, removed, _)| at == place && removed == object),
                            "seed {seed}: removal of {object:?} recorded, never done"
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// Guarantees 8 and 10: waits within their bound, tables within their budgets.
    fn check_bounds(&self) {
        let seed = self.cfg.seed;
        let archive = self.archive.as_ref().unwrap();
        let values = self.settings.values();
        let waits = archive.waits();
        for (index, class) in WorkClass::ALL.iter().enumerate() {
            let bound = archive.wait_bound_turns(*class);
            assert!(
                waits.turns_max[index] <= bound,
                "seed {seed}: {class:?} waited {} turns, bound {bound}",
                waits.turns_max[index]
            );
        }
        assert!(archive.window_len() as u64 <= values.window_entries_max);
        assert!(archive.queue_len(WorkClass::Repair) as u64 <= values.queue_slots_max);
        assert!(archive.queue_len(WorkClass::New) as u64 <= values.incoming_slots_max);
        let wishes_max = values.window_entries_max + 3 * self.stores.len() as u64 + 4;
        assert!(
            archive.wishes_in_flight() as u64 <= wishes_max,
            "seed {seed}: {} wishes in flight",
            archive.wishes_in_flight()
        );
    }

    /// Guarantee 4, checked in pairs: the core's count equals a count made here from the
    /// definition, and never exceeds the distinct nodes holding copies.
    pub fn check_counts(&self) {
        let values = self.settings.values();
        let now = self.host_now();
        for record in self.index.objects.values() {
            let core = valid_count(record, &self.index.places, values.count_level, now);
            let mut nodes = BTreeSet::new();
            for copy in &record.copies {
                let CopyState::Verified { at } = copy.state else {
                    continue;
                };
                let Some(spot) = self.cfg.spots.iter().find(|spot| spot.place == copy.place) else {
                    continue;
                };
                if now.0.saturating_sub(at.0) <= spot.check_age_ms {
                    let node = match values.count_level {
                        DomainLevel::Site => spot.site,
                        DomainLevel::Device => grouped_device(&self.cfg.groups, spot.device),
                        DomainLevel::Volume => spot.volume,
                    };
                    nodes.insert(node);
                }
            }
            assert_eq!(
                core,
                nodes.len() as u64,
                "seed {}: count of {:?}",
                self.cfg.seed,
                record.object
            );
            let spread = spread(record, &self.index.places, values.count_level, now);
            assert!(
                spread.copies == core && spread.media_kinds <= core && spread.offline <= core,
                "seed {}: 3-2-1 picture of {:?} counts more than its nodes: {spread:?}",
                self.cfg.seed,
                record.object
            );
        }
    }

    /// Guarantee 5: at the moment a place removes a copy, other intact copies stand on enough
    /// distinct devices, one at another site.
    pub fn check_removal(&self, index: usize, object: ObjectId) {
        if self.governed.disposed.contains(&object) {
            return;
        }
        let removed = &self.stores[index].spot;
        let removed_device = grouped_device(&self.cfg.groups, removed.device);
        let values = self.settings.values();
        let mut devices = BTreeSet::new();
        let mut other_sites = BTreeSet::new();
        for store in self
            .stores
            .iter()
            .filter(|store| !store.lost && store.intact(object))
        {
            let device = grouped_device(&self.cfg.groups, store.spot.device);
            if device == removed_device {
                continue;
            }
            devices.insert(device);
            if store.spot.site != removed.site {
                other_sites.insert(device);
            }
        }
        assert!(
            devices.len() as u64 >= values.removal_devices_min
                && other_sites.len() as u64 >= values.removal_other_sites_min,
            "seed {}: removal of {object:?} at {:?} leaves {} devices, {} at other sites",
            self.cfg.seed,
            removed.place,
            devices.len(),
            other_sites.len()
        );
    }

    /// No Remove leaves before the facts it rests on are durable: at every Remove wish, the
    /// index a restart would rebuild from the durable journal records already holds the
    /// removal's approval, its witnesses, and the witness copies as checked. Checked against
    /// the records in the files, never against the archive's own counter of pending facts.
    pub fn check_removal_rests_on_durable_facts(&mut self, object: ObjectId, place: PlaceId) {
        *self
            .faults
            .entry("remove checked against the durable journal")
            .or_insert(0) += 1;
        if self.journal_answer {
            *self
                .faults
                .entry("remove released by a journal answer")
                .or_insert(0) += 1;
        }
        let Some(live) = self.index.objects.get(&object).cloned() else {
            return;
        };
        let durable = self.durable_index();
        let seed = self.cfg.seed;
        let Some(kept) = durable.objects.get(&object) else {
            panic!("seed {seed}: Remove of {object:?} at {place:?} before the object is durable");
        };
        assert!(
            kept.approvals.contains(&place),
            "seed {seed}: Remove of {object:?} at {place:?} before its approval is durable"
        );
        for (witness, removal) in live.witnesses.iter().filter(|(_, at)| *at == place) {
            assert!(
                kept.witnesses.contains(&(*witness, *removal)),
                "seed {seed}: Remove of {object:?} at {place:?} before witness {witness:?} \
                 is durable"
            );
        }
        for copy in live.copies.iter().filter(|copy| copy.place != place) {
            let durable_copy = kept.copies.iter().find(|other| other.place == copy.place);
            assert_eq!(
                durable_copy.map(|other| &other.state),
                Some(&copy.state),
                "seed {seed}: Remove of {object:?} at {place:?} before the check of the copy at \
                 {:?} is durable",
                copy.place
            );
        }
    }

    /// The index a restart would rebuild: the journal records that are durable at some place
    /// still at hand (or that only places lying about their flush hold, as the archive cannot
    /// tell), in order, up to the first record that is not.
    pub fn durable_index(&self) -> Index {
        let mut draft = self.cfg.settings.clone();
        draft.writer = super::setup::writer(251);
        let (mut fresh, _) = Archive::open(check(&draft), StandHash, TimeMs(0), Epoch(1));
        let mut rebuilt = Index::default();
        for round in self.journal_rounds() {
            let MergeInput::Round { number, writer, .. } = &round else {
                continue;
            };
            if !self.durable_somewhere((number.0, *writer)) {
                break;
            }
            let step = fresh.step(TimeMs(0), &Command::Merge(round));
            if fresh.stop().is_some() {
                break;
            }
            rebuilt.take_step(&step);
        }
        rebuilt
    }

    /// True when a restart would read record `key`.
    fn durable_somewhere(&self, key: (u64, PlaceId)) -> bool {
        let holders: Vec<&super::store::Store> = self
            .stores
            .iter()
            .filter(|store| !store.lost && store.journal.contains_key(&key))
            .collect();
        holders.iter().any(|store| {
            store.journal.get(&key).is_some_and(|record| record.durable)
                || store.medium.lies_about_flush
        })
    }

    /// No Remove rests on a witness check from before the witness's hold: at every Remove wish,
    /// every place that granted a hold on the object since this removal was approved, and whose
    /// hold still runs, was checked by a check asked after that hold was granted. Judged from
    /// the wishes and answers the stores saw, never from the archive's own state.
    pub fn check_witnesses_checked_after_their_holds(&mut self, object: ObjectId, place: PlaceId) {
        let record = &mut self.witnessing_record;
        record.order += 1;
        let before = record.last_remove.insert(object, record.order).unwrap_or(0);
        let Some(&approved) = self.witnessing_record.approved.get(&(object, place)) else {
            return;
        };
        let since = approved.max(before);
        // A hold counts for this removal only before the next approval of the same object: a
        // later removal's holds are its own (an overlap is skipped, never judged wrongly).
        let until_next = self
            .witnessing_record
            .approved
            .iter()
            .filter(|((other, at), order)| *other == object && *at != place && **order > since)
            .map(|(_, order)| *order)
            .min()
            .unwrap_or(u64::MAX);
        let now = self.now;
        let seed = self.cfg.seed;
        let record = &self.witnessing_record;
        for (&(held_object, witness), grants) in &record.granted {
            if held_object != object || witness == place {
                continue;
            }
            // This removal's holds at the witness that still run now.
            let running: Vec<u64> = grants
                .iter()
                .filter(|&&(granted, until)| {
                    granted >= since && granted <= until_next && until > now
                })
                .map(|&(granted, _)| granted)
                .collect();
            let dropped = record.dropped.get(&(object, witness)).copied().unwrap_or(0);
            if running.iter().all(|&granted| granted < dropped) {
                continue;
            }
            let checked = record.checked.get(&(object, witness)).copied();
            assert!(
                running
                    .iter()
                    .any(|&granted| checked.is_some_and(|asked| asked > granted)),
                "seed {seed}: Remove of {object:?} at {place:?} rests on witness {witness:?}, \
                 whose running holds {running:?} were none checked after they began (last \
                 check asked at {checked:?})"
            );
        }
    }

    /// The index rebuilt from the journals in the files alone, up to the writer's head.
    pub fn rebuilt_index(&self) -> Index {
        let archive = self.archive.as_ref().unwrap();
        let head = archive.head().map_or(0, |link| link.number.0);
        let mut draft = self.cfg.settings.clone();
        draft.writer = super::setup::writer(250);
        let (mut fresh, _) = Archive::open(check(&draft), StandHash, TimeMs(0), Epoch(1));
        let mut rebuilt = Index::default();
        for round in self.journal_rounds() {
            if let MergeInput::Round { number, .. } = &round
                && number.0 > head
            {
                break;
            }
            let step = fresh.step(TimeMs(0), &Command::Merge(round));
            assert!(
                fresh.stop().is_none(),
                "seed {}: the rebuild stopped",
                self.cfg.seed
            );
            rebuilt.take_step(&step);
        }
        rebuilt
    }

    /// Guarantee 6: the live index equals one rebuilt from the files, byte for byte.
    pub fn check_rebuild(&mut self) {
        let rebuilt = self.rebuilt_index();
        self.rebuild_checks += 1;
        if rebuilt.bytes() != self.index.bytes() {
            let live: BTreeSet<_> = self.index.objects.keys().collect();
            let files: BTreeSet<_> = rebuilt.objects.keys().collect();
            let differing: Vec<_> = self
                .index
                .objects
                .iter()
                .filter(|(id, record)| rebuilt.objects.get(id) != Some(record))
                .map(|(id, _)| *id)
                .collect();
            panic!(
                "seed {}: live index differs from the files: only live {:?}, \
                 only files {:?}, differing {:?}",
                self.cfg.seed,
                live.difference(&files).collect::<Vec<_>>(),
                files.difference(&live).collect::<Vec<_>>(),
                differing
            );
        }
    }

    /// After the calm end: everything offered is accepted, nothing is lost, every copy the
    /// index counts is intact in the world, repair reached what the places allow, and the
    /// files rebuild the index.
    pub fn final_checks(&mut self) {
        let seed = self.cfg.seed;
        let archive = self.archive.as_ref().expect("open at the end");
        assert!(archive.is_running(), "seed {seed}: not running at the end");
        for object in &self.offered {
            let log = self.object_log.get(object).cloned().unwrap_or_default();
            assert!(
                self.accepted.contains(object),
                "seed {seed}: {object:?} never accepted:\n{}",
                log.join("\n")
            );
        }
        for object in self.accepted.clone() {
            self.final_object(object);
        }
        self.check_rebuild();
    }

    fn final_object(&self, object: ObjectId) {
        if self.governed.disposed.contains(&object) {
            return;
        }
        let seed = self.cfg.seed;
        let values = self.settings.values();
        let now = self.host_now();
        assert!(
            self.stores
                .iter()
                .any(|store| !store.lost && store.intact(object)),
            "seed {seed}: {object:?} lost from the world"
        );
        let record = self.index.objects.get(&object).expect("entry");
        self.check_correction_links(object, record);
        for copy in record
            .copies
            .iter()
            .filter(|copy| is_fresh(copy, &self.index.places, now))
        {
            let store = &self.stores[self.store_index(copy.place).unwrap()];
            assert!(
                store.intact(object),
                "seed {seed}: {object:?} counted at {:?} but not intact there",
                copy.place
            );
        }
        let mut reachable_devices = BTreeSet::new();
        for store in &self.stores {
            let unreadable = store.files.get(&object).is_some_and(|file| file.unreadable);
            let removed = record.copy_at(store.id()) == Some(CopyState::Removed);
            if !unreadable && !removed {
                reachable_devices.insert(grouped_device(&self.cfg.groups, store.spot.device));
            }
        }
        let expected = values.copies_target.min(reachable_devices.len() as u64);
        let count = valid_count(record, &self.index.places, values.count_level, now);
        if count < expected {
            let places: Vec<String> = self
                .stores
                .iter()
                .map(|store| {
                    format!(
                        "place {} site {} device {} age {}d attached {} lost {}: \
                         file {:?}, index {:?}",
                        store.spot.place.0[15],
                        store.spot.site,
                        store.spot.device,
                        store.spot.check_age_ms / super::setup::DAY_MS,
                        store.attached,
                        store.lost,
                        store
                            .files
                            .get(&object)
                            .map(|file| (file.content == object, file.unreadable)),
                        record.copy_at(store.id())
                    )
                })
                .collect();
            panic!(
                "seed {seed}: {object:?} has {count} valid copies, expected {expected} \
                 at {now:?}:\n{}",
                places.join("\n")
            );
        }
    }
}

impl World {
    /// A correction's link is kept both ways: the successor names what it supersedes, and
    /// what an object supersedes is retired (the first correction of it stands).
    fn check_correction_links(&self, object: ObjectId, record: &ObjectRecord) {
        let seed = self.cfg.seed;
        if let Some(by) = record.superseded_by {
            let successor = self.index.objects.get(&by).expect("successor entry");
            assert!(
                successor.supersedes.contains(&object),
                "seed {seed}: {by:?} does not name {object:?} it supersedes"
            );
        }
        for retired in &record.supersedes {
            let entry = self.index.objects.get(retired).expect("retired entry");
            assert!(
                entry.superseded_by.is_some(),
                "seed {seed}: {retired:?} superseded by {object:?} but not retired"
            );
        }
    }
}

fn check(draft: &SettingsDraft) -> Settings {
    super::setup::check(draft)
}

/// What the stores saw of holds and checks, and when a person approved each removal.
#[derive(Debug, Default)]
pub struct WitnessRecord {
    /// A running number for every hold or check seen, so order counts, not the clock: a check
    /// the archive asks in the very step that takes a hold's answer comes after the hold.
    order: u64,
    /// Hold and check wishes not yet answered: (is a hold, object, place, asked at, duration).
    asked: BTreeMap<WishId, (bool, ObjectId, PlaceId, u64, u64)>,
    /// Every hold granted at each place that may still run: (its order, until on the clock).
    pub granted: BTreeMap<(ObjectId, PlaceId), Vec<(u64, u64)>>,
    /// The order in which the latest good check of each copy was asked.
    pub checked: BTreeMap<(ObjectId, PlaceId), u64>,
    /// The order of a person's approval of removing each copy.
    pub approved: BTreeMap<(ObjectId, PlaceId), u64>,
    /// The order of the latest Remove wish of each object: a hold granted before it belonged
    /// to that removal, not to a later one.
    pub last_remove: BTreeMap<ObjectId, u64>,
    /// The order in which a check asked at a place was forgotten, or came back other than
    /// intact: the place was dropped as a witness, and a later removal does not rest
    /// on it unless it is held and checked again.
    pub dropped: BTreeMap<(ObjectId, PlaceId), u64>,
}

impl WitnessRecord {
    /// Notes a person's approval of removing the copy at `place`, in the running order.
    pub fn approve(&mut self, object: ObjectId, place: PlaceId) {
        self.order += 1;
        let _earlier = self.approved.insert((object, place), self.order);
    }

    /// Notes a hold or check wish as it leaves.
    pub fn asked(&mut self, wish: &Wish, now: u64) {
        let entry = match wish.kind {
            WishKind::Hold {
                place,
                object,
                duration,
            } => (true, object, place, now, duration.0),
            WishKind::Check { place, object } => {
                self.order += 1;
                (false, object, place, self.order, 0)
            }
            WishKind::Forget { wish: forgotten } => {
                if let Some((false, object, place, _, _)) = self.asked.remove(&forgotten) {
                    self.order += 1;
                    let _earlier = self.dropped.insert((object, place), self.order);
                }
                return;
            }
            _ => return,
        };
        let _earlier = self.asked.insert(wish.id, entry);
    }

    /// Notes a granted hold or a good check as its answer arrives.
    pub fn answered(&mut self, wish: WishId, answer: &WishAnswer, now: u64) {
        let Some((hold, object, place, asked, duration)) = self.asked.remove(&wish) else {
            return;
        };
        match answer {
            WishAnswer::Held { .. } if hold => {
                self.order += 1;
                let grants = self.granted.entry((object, place)).or_default();
                grants.retain(|&(_, until)| until > now);
                grants.push((self.order, now + duration));
            }
            WishAnswer::Hashed(found) if !hold && *found == object => {
                let _earlier = self.checked.insert((object, place), asked);
            }
            _ if !hold => {
                // Damaged, missing or failed: the archive drops this witness.
                self.order += 1;
                let _earlier = self.dropped.insert((object, place), self.order);
            }
            _ => {}
        }
    }
}
