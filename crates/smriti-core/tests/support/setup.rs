//! Ids, settings and declarations to start from, and the stand-in chain hash.

use smriti_core::*;

/// A stand-in for SHA-256: four FNV-1a passes with different first bytes. Deterministic, and
/// any change of a byte changes it, which is all the core's chain checks need in tests.
#[derive(Clone, Copy, Debug, Default)]
pub struct StandHash;

impl ChainHash for StandHash {
    fn digest(&self, bytes: &[u8]) -> RecordHash {
        let mut out = [0_u8; 32];
        for lane in 0..4_u8 {
            let mut salted = vec![lane, 0x5a, lane];
            salted.extend_from_slice(bytes);
            let part = fnv1a(&salted).to_le_bytes();
            out[usize::from(lane) * 8..usize::from(lane) * 8 + 8].copy_from_slice(&part);
        }
        RecordHash(out)
    }
}

/// The id of invented object `n`.
pub fn object(n: u64) -> ObjectId {
    let mut bytes = [0_u8; 32];
    bytes[..8].copy_from_slice(&n.to_le_bytes());
    bytes[8] = 0xA5;
    bytes[31] = 1;
    ObjectId(bytes)
}

/// The size of invented object `n`, as `incoming` offers it.
pub fn size_of_object(object: ObjectId) -> u64 {
    1_000 + u64::from_le_bytes(object.0[..8].try_into().unwrap())
}

/// What a place whose field is too narrow keeps of an object: a cut-short file.
pub fn cut_short(object: ObjectId) -> ObjectId {
    let mut bytes = object.0;
    bytes[31] = 0xC7;
    ObjectId(bytes)
}

/// Bytes that are not object `n`: what a damaged copy of it holds.
pub fn garbage(n: u64) -> ObjectId {
    let mut bytes = [0xEE_u8; 32];
    bytes[4..12].copy_from_slice(&n.to_le_bytes());
    ObjectId(bytes)
}

/// The UUID of invented place `n`.
pub fn place(n: u8) -> PlaceId {
    let mut bytes = [0_u8; 16];
    bytes[0] = 0x70;
    bytes[3] = n;
    bytes[15] = n;
    PlaceId(bytes)
}

/// The writer id of engine `n`.
pub fn writer(n: u8) -> PlaceId {
    let mut bytes = [0_u8; 16];
    bytes[0] = 0x77;
    bytes[3] = n;
    bytes[15] = n;
    PlaceId(bytes)
}

pub const DAY_MS: u64 = 86_400_000;
pub const YEAR_MS: u64 = 365 * DAY_MS;

/// Small budgets, so the tests reach every limit.
pub fn small_settings(engine: u8) -> SettingsDraft {
    let mut draft = SettingsDraft::new(writer(engine));
    draft.window_entries_max = 8;
    draft.queue_slots_max = 16;
    draft.incoming_slots_max = 16;
    draft.places_max = 16;
    draft.domain_nodes_max = 64;
    draft.journal_batch_facts_max = 16;
    draft.scan_batch_max = 8;
    draft.wish_deadline_ms = 30_000;
    draft.hold_ms = 600_000;
    draft.hold_margin_ms = 60_000;
    draft.check_lead_ms = DAY_MS;
    draft.scan_idle_ms = 24 * 3_600_000;
    draft
}

pub fn check(draft: &SettingsDraft) -> Settings {
    Settings::check(draft).expect("valid settings")
}

/// One place of a tree: its site, device and volume numbers and what it can do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub place: PlaceId,
    pub site: u32,
    pub device: u32,
    pub volume: u32,
    pub can_hold: bool,
    pub offline_only: bool,
    pub check_age_ms: u64,
}

/// Domain ids: sites from 100, devices from 200, volumes from 300.
pub fn site_id(n: u32) -> DomainId {
    DomainId(100 + n)
}
pub fn device_id(n: u32) -> DomainId {
    DomainId(200 + n)
}
pub fn volume_id(n: u32) -> DomainId {
    DomainId(300 + n)
}

/// The device a spot's device counts as: the device of its group, if it is a disk of one.
pub fn grouped_device(groups: &[DeviceGroup], device: u32) -> u32 {
    groups
        .iter()
        .find(|group| group.disks.contains(&device_id(device)))
        .map_or(device, |group| group.device.0 - 200)
}

/// The declarations of a tree, parents first, each node once.
pub fn declarations(spots: &[Spot]) -> Vec<Command> {
    let mut commands = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for spot in spots {
        let nodes = [
            (site_id(spot.site), DomainLevel::Site, None),
            (
                device_id(spot.device),
                DomainLevel::Device,
                Some(site_id(spot.site)),
            ),
            (
                volume_id(spot.volume),
                DomainLevel::Volume,
                Some(device_id(spot.device)),
            ),
        ];
        for (node, level, parent) in nodes {
            if seen.insert(node) {
                commands.push(Command::DeclareDomain(DomainDeclaration {
                    node,
                    level,
                    parent,
                    shock_ppb_year: PartsPerBillion(1_000_000),
                }));
            }
        }
        commands.push(Command::DeclarePlace(place_declaration(spot)));
    }
    commands
}

pub fn place_declaration(spot: &Spot) -> PlaceDeclaration {
    PlaceDeclaration {
        place: spot.place,
        volume: volume_id(spot.volume),
        can_hold: spot.can_hold,
        offline_only: spot.offline_only,
        check_age_max: DurationMs(spot.check_age_ms),
        failure_ppb_year: PartsPerBillion(20_000_000),
        damage_ppb_year: PartsPerBillion(5_000_000),
    }
}

/// Four places: two sites; site 0 has two devices, one of them with two volumes (two folders
/// on one disk); site 1 has one device.
pub fn four_places() -> Vec<Spot> {
    let spot = |n: u8, site, device, volume| Spot {
        place: place(n),
        site,
        device,
        volume,
        can_hold: true,
        offline_only: false,
        check_age_ms: 30 * DAY_MS,
    };
    vec![
        spot(1, 0, 0, 0),
        spot(2, 0, 0, 1),
        spot(3, 0, 1, 2),
        spot(4, 1, 2, 3),
    ]
}

/// Five places on four devices at three sites.
pub fn five_places() -> Vec<Spot> {
    let spot = |n: u8, site, device, volume| Spot {
        place: place(n),
        site,
        device,
        volume,
        can_hold: true,
        offline_only: false,
        check_age_ms: 30 * DAY_MS,
    };
    vec![
        spot(1, 0, 0, 0),
        spot(2, 0, 1, 1),
        spot(3, 1, 2, 2),
        spot(4, 2, 3, 3),
        spot(5, 2, 3, 4),
    ]
}

pub fn incoming(n: u64) -> Incoming {
    Incoming {
        object: object(n),
        size: ByteCount(1_000 + n),
        derived_from: None,
        foreign: vec![ForeignDigest {
            method: "sender-data-sha256".to_owned(),
            value: vec![7; 32],
        }],
    }
}

/// A direct harness for attack tests: one archive, every wish kept, answered by hand or with a
/// good default answer.
pub struct Bench {
    pub archive: Archive<StandHash>,
    pub draft: SettingsDraft,
    pub index: super::index::Index,
    pub now: u64,
    pub pending: Vec<Wish>,
    pub events: Vec<EventKind>,
    pub failures: Vec<Failure>,
    pub boot: u64,
}

impl Bench {
    /// Opens an archive with no journal, declares `spots` and attaches them all.
    pub fn new(draft: &SettingsDraft, spots: &[Spot]) -> Bench {
        let (archive, step) = Archive::open(check(draft), StandHash, TimeMs(1_000), Epoch(1));
        let mut bench = Bench {
            archive,
            draft: draft.clone(),
            index: super::index::Index::default(),
            now: 1_000,
            pending: Vec::new(),
            events: Vec::new(),
            failures: Vec::new(),
            boot: 1,
        };
        bench.keep(&step);
        bench.pending.clear();
        bench.step(Command::Merge(MergeInput::End));
        for command in declarations(spots) {
            assert_eq!(bench.step(command).answer, Answer::Taken);
        }
        for spot in spots {
            bench.attach(spot.place);
        }
        bench
    }

    pub fn attach(&mut self, place: PlaceId) -> Step {
        let holder_boot = self.boot;
        self.step(Command::Place(PlaceChange::Attached { place, holder_boot }))
    }

    pub fn step(&mut self, command: Command) -> Step {
        self.now += 1;
        let step = self.archive.step(TimeMs(self.now), &command);
        self.keep(&step);
        step
    }

    pub fn keep(&mut self, step: &Step) {
        for wish in &step.wishes {
            match wish.kind {
                WishKind::Forget { wish: gone } => self.pending.retain(|kept| kept.id != gone),
                _ => self.pending.push(wish.clone()),
            }
        }
        self.index.take_step(step);
        self.events
            .extend(step.events.iter().map(|event| event.kind.clone()));
        self.failures.extend(step.failures.iter().copied());
    }

    /// Moves time to `at` and ticks.
    pub fn tick_at(&mut self, at: u64) -> Step {
        self.now = at.max(self.now);
        let step = self.archive.step(TimeMs(self.now), &Command::Tick);
        self.keep(&step);
        step
    }

    /// Takes the first pending wish `wanted` says yes to.
    pub fn take(&mut self, wanted: impl Fn(&WishKind) -> bool) -> Option<Wish> {
        let index = self.pending.iter().position(|wish| wanted(&wish.kind))?;
        Some(self.pending.remove(index))
    }

    pub fn answer(&mut self, wish: &Wish, answer: WishAnswer) -> Step {
        self.pending.retain(|kept| kept.id != wish.id);
        self.step(Command::Answer {
            wish: wish.id,
            answer,
        })
    }

    /// The answer a sound world gives.
    pub fn good_answer(&self, wish: &Wish) -> Option<WishAnswer> {
        Some(match &wish.kind {
            WishKind::Publish { .. } => WishAnswer::Published,
            WishKind::ReadBack { object, .. } | WishKind::Check { object, .. } => {
                WishAnswer::Hashed(*object)
            }
            WishKind::Hold { duration, .. } => WishAnswer::Held {
                duration: *duration,
                holder_boot: self.boot,
            },
            WishKind::Remove { .. } => WishAnswer::Removed,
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
            WishKind::Forget { .. } | WishKind::ReadJournals => return None,
            _ => WishAnswer::Done,
        })
    }

    /// Answers every pending wish well, oldest first, until none is left or `rounds` ran out.
    pub fn settle(&mut self, rounds: usize) {
        for _ in 0..rounds {
            let Some(wish) = self.pending.first().cloned() else {
                return;
            };
            match self.good_answer(&wish) {
                Some(answer) => {
                    self.answer(&wish, answer);
                }
                None => {
                    self.pending.remove(0);
                }
            }
        }
    }

    pub fn has_event(&self, wanted: impl Fn(&EventKind) -> bool) -> bool {
        self.events.iter().any(wanted)
    }
}
