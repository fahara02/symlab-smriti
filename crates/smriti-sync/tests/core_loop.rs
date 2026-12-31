//! The connection to smriti-core, end to end: a real archive asks to compare with another
//! engine; the edge runs the comparison over a line with faults from the archive's own index
//! (`compare_entry`), answers page by page, pulls each missing object verified, and offers it;
//! the archive accepts it by its usual safe write. Objects the archive holds are never pulled.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    clippy::wildcard_enum_match_arm,
    missing_docs,
    unused_results,
    clippy::let_underscore_must_use,
    clippy::excessive_nesting,
    clippy::too_many_arguments,
    clippy::type_complexity,
    clippy::print_stdout,
    clippy::float_arithmetic
)]

mod support;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use sha2::{Digest as _, Sha256};
use smriti_core::*;
use smriti_sync::{CompareConfig, Difference, TransferConfig, classify};
use support::*;

struct Sha;
impl ChainHash for Sha {
    fn digest(&self, bytes: &[u8]) -> RecordHash {
        RecordHash(Sha256::digest(bytes).into())
    }
}

const PLACE: PlaceId = PlaceId([0x70; 16]);
const PEER: PeerId = PeerId([0x51; 16]);

/// The edge of engine B: one sound place, the index, the pick-up place, and the line to A.
struct Edge {
    archive: Archive<Sha>,
    now: u64,
    queue: VecDeque<Wish>,
    index: BTreeMap<ObjectId, ObjectRecord>,
    files: BTreeMap<ObjectId, Vec<u8>>,
    temps: BTreeMap<WishId, Vec<u8>>,
    incoming: BTreeMap<ObjectId, Vec<u8>>,
    events: Vec<EventKind>,
    pulled: Vec<ObjectId>,
    difference: Option<Difference>,
}

impl Edge {
    fn new() -> Edge {
        let settings = Settings::check(&SettingsDraft::new(PlaceId([7; 16]))).unwrap();
        let (archive, _) = Archive::open(settings, Sha, TimeMs(0), Epoch(1));
        let mut edge = Edge {
            archive,
            now: 0,
            queue: VecDeque::new(),
            index: BTreeMap::new(),
            files: BTreeMap::new(),
            temps: BTreeMap::new(),
            incoming: BTreeMap::new(),
            events: Vec::new(),
            pulled: Vec::new(),
            difference: None,
        };
        edge.command(Command::Merge(MergeInput::End));
        let nodes = [
            (DomainId(1), DomainLevel::Site, None),
            (DomainId(2), DomainLevel::Device, Some(DomainId(1))),
            (DomainId(3), DomainLevel::Volume, Some(DomainId(2))),
        ];
        for (node, level, parent) in nodes {
            let shock_ppb_year = PartsPerBillion(1_000);
            edge.command(Command::DeclareDomain(DomainDeclaration {
                node,
                level,
                parent,
                shock_ppb_year,
            }));
        }
        edge.command(Command::DeclarePlace(PlaceDeclaration {
            place: PLACE,
            volume: DomainId(3),
            can_hold: true,
            offline_only: false,
            check_age_max: DurationMs(30 * 86_400_000),
            failure_ppb_year: PartsPerBillion(1_000),
            damage_ppb_year: PartsPerBillion(1_000),
        }));
        edge.command(Command::Place(PlaceChange::Attached {
            place: PLACE,
            holder_boot: 1,
        }));
        edge
    }

    fn command(&mut self, command: Command) -> Step {
        self.now += 1;
        let step = self.archive.step(TimeMs(self.now), &command);
        assert!(
            !matches!(step.answer, Answer::Fault(_)),
            "{:?}",
            step.answer
        );
        for event in &step.events {
            if let EventKind::Committed { facts, .. } = &event.kind {
                for fact in facts {
                    if let Some(record) = ObjectRecord::from_accepted(fact) {
                        self.index.entry(record.object).or_insert(record);
                    } else if let Some(record) = fact.object().and_then(|o| self.index.get_mut(&o))
                    {
                        record.apply(fact);
                    }
                }
            }
            self.events.push(event.kind.clone());
        }
        self.queue.extend(step.wishes.iter().cloned());
        step
    }

    fn offer(&mut self, invented: &Invented) {
        let bytes = invented.bytes();
        let object = invented.id();
        self.incoming.insert(object, bytes);
        let size = ByteCount(u64::from(invented.size));
        self.command(Command::Accept(Incoming {
            object,
            size,
            derived_from: None,
            foreign: Vec::new(),
        }));
    }

    fn settle(&mut self, peer: &Engine) {
        for _ in 0..100_000 {
            let Some(wish) = self.queue.pop_front() else {
                return;
            };
            if let Some(answer) = self.carry_out(&wish, peer) {
                self.command(Command::Answer {
                    wish: wish.id,
                    answer,
                });
            }
            if let WishKind::Pull { object, .. } = wish.kind {
                let Some(bytes) = self.incoming.get(&object) else {
                    continue;
                };
                let size = ByteCount(bytes.len() as u64);
                self.command(Command::Accept(Incoming {
                    object,
                    size,
                    derived_from: None,
                    foreign: Vec::new(),
                }));
            }
        }
        panic!("the edge did not settle");
    }

    fn carry_out(&mut self, wish: &Wish, peer: &Engine) -> Option<WishAnswer> {
        Some(match &wish.kind {
            WishKind::ReadJournals | WishKind::Forget { .. } => return None,
            WishKind::WriteTemp { object, source, .. } => {
                let bytes = match source {
                    Source::Incoming => self.incoming.get(object),
                    Source::Place(_) => self.files.get(object),
                };
                self.temps
                    .insert(wish.id, bytes.cloned().unwrap_or_default());
                WishAnswer::Done
            }
            WishKind::Publish { temp, object, .. } => {
                let bytes = self.temps.remove(temp).unwrap_or_default();
                match self.files.get(object) {
                    Some(there) if *there == bytes => WishAnswer::AlreadyThere,
                    Some(_) => WishAnswer::Mismatch,
                    None => {
                        self.files.insert(*object, bytes);
                        WishAnswer::Published
                    }
                }
            }
            WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                match self.files.get(object) {
                    Some(bytes) => WishAnswer::Hashed(ObjectId(Sha256::digest(bytes).into())),
                    None => WishAnswer::NotFound,
                }
            }
            WishKind::Hold { duration, .. } => WishAnswer::Held {
                duration: *duration,
                holder_boot: 1,
            },
            WishKind::Remove { .. } => WishAnswer::Removed,
            WishKind::Scan { .. } => WishAnswer::Scanned {
                objects: Vec::new(),
                end: true,
            },
            WishKind::Fetch { object } => WishAnswer::Fetched(self.index.get(object).cloned()),
            WishKind::Compare { after, limit, .. } => self.compare_page(peer, *after, *limit),
            WishKind::Pull { object, .. } => self.pull(peer, *object),
            _ => WishAnswer::Done,
        })
    }

    /// This engine's index as (id, state) pairs, by the core's own function.
    fn as_engine(&self) -> Engine {
        let entries = self
            .index
            .values()
            .map(|record| compare_entry(record, &Sha))
            .collect();
        Engine::new(entries, BTreeMap::new())
    }

    fn compare_page(&mut self, peer: &Engine, after: Option<ObjectId>, limit: u32) -> WishAnswer {
        if self.difference.is_none() {
            let here = self.as_engine();
            let faults = Faults::of_seed(4);
            let (asker, _) = compare_over(peer, &here, (faults, 4), CompareConfig::default());
            self.difference = Some(classify(asker.found()));
        }
        let difference = self.difference.as_ref().unwrap();
        let rest: Vec<ObjectId> = difference
            .missing_here
            .iter()
            .copied()
            .filter(|o| after.is_none_or(|a| *o > a))
            .collect();
        let page: Vec<ObjectId> = rest.iter().copied().take(limit as usize).collect();
        WishAnswer::Compared {
            end: page.len() == rest.len(),
            missing_here: page,
            tally: difference.tally(),
        }
    }

    fn pull(&mut self, peer: &Engine, object: ObjectId) -> WishAnswer {
        let mut scratch = Engine::new(Vec::new(), BTreeMap::new());
        let config = {
            let mut value = TransferConfig::default();
            value.piece_min = 1024;
            value
        };
        let report = pull_over(
            peer,
            &mut scratch,
            &[object],
            (Faults::of_seed(5), 5),
            (config, 1, 3),
        );
        if report.accepted != 1 {
            return WishAnswer::Failed(WishFailure::Io);
        }
        self.incoming
            .insert(object, scratch.objects[&object].bytes());
        self.pulled.push(object);
        WishAnswer::Done
    }
}

/// Engine A: every invented object held, with pairs made the core's way.
fn peer_of(objects: &[Invented]) -> Engine {
    let mut entries = Vec::new();
    let mut held = BTreeMap::new();
    for invented in objects {
        let mut record =
            ObjectRecord::new(invented.id(), ByteCount(u64::from(invented.size)), None);
        record.copies.push(CopyRecord {
            place: PlaceId([9; 16]),
            state: CopyState::Verified { at: TimeMs(1) },
        });
        entries.push(compare_entry(&record, &Sha));
        held.insert(invented.id(), *invented);
    }
    Engine::new(entries, held)
}

// covers: REQ-SYNC-014, REQ-SYNC-020
#[test]
fn an_archive_compares_pulls_and_accepts_only_what_it_lacks() {
    let invented: Vec<Invented> = (0..150)
        .map(|n| Invented {
            n: 5_000 + n,
            size: 8 + (n * 97 % 9_000) as u32,
        })
        .collect();
    let (shared, rest) = invented.split_at(60);
    let (only_a, only_b) = rest.split_at(80);
    let mut a_objects = shared.to_vec();
    a_objects.extend_from_slice(only_a);
    let peer = peer_of(&a_objects);

    let mut edge = Edge::new();
    for object in shared.iter().chain(only_b) {
        edge.offer(object);
    }
    edge.settle(&peer);
    assert_eq!(edge.index.len(), 70);

    edge.command(Command::Compare { peer: PEER });
    edge.settle(&peer);

    let wanted: BTreeSet<ObjectId> = only_a.iter().map(Invented::id).collect();
    let pulled: BTreeSet<ObjectId> = edge.pulled.iter().copied().collect();
    assert_eq!(
        pulled, wanted,
        "exactly the objects only A holds are pulled"
    );
    assert_eq!(edge.pulled.len(), wanted.len(), "each once");
    for object in &wanted {
        let record = &edge.index[object];
        assert_eq!(
            Presence::of(record),
            Presence::Held,
            "pulled and accepted by the safe write"
        );
        assert_eq!(edge.files[object], edge.incoming[object]);
    }
    let end = edge.events.iter().find_map(|e| match e {
        EventKind::Compared {
            tally,
            pulled,
            complete,
            ..
        } => Some((*tally, *pulled, *complete)),
        _ => None,
    });
    let (tally, pulled, complete) = end.expect("the comparison ended");
    assert!(complete);
    assert_eq!(pulled, 80);
    assert_eq!((tally.missing_here, tally.missing_there), (80, 10));

    // A second comparison finds nothing left to pull.
    edge.difference = None;
    edge.pulled.clear();
    edge.command(Command::Compare { peer: PEER });
    edge.settle(&peer);
    assert!(edge.pulled.is_empty());
}
