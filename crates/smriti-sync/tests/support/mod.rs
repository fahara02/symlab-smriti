//! The test world of smriti-sync: invented engines with overlapping archives, a line that
//! drops, repeats, delays, reorders, damages and cuts, and drivers that run a comparison and
//! the transfers over it. Invented data only.
#![allow(dead_code, clippy::too_many_arguments)]

use std::cell::Cell as Flip;
use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest as _, Sha256};
use smriti_core::{CompareEntry, CompareState, ObjectId, Presence};
use smriti_sync::*;

/// A small seeded generator (splitmix64).
#[derive(Clone, Debug)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
    pub fn ppm(&mut self, ppm: u64) -> bool {
        self.below(1_000_000) < ppm
    }
}

/// An invented object: its number and size. Its bytes are drawn from its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invented {
    pub n: u64,
    pub size: u32,
}

impl Invented {
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0_u8; self.size as usize];
        let mut reader = blake3::Hasher::new()
            .update(&self.n.to_le_bytes())
            .finalize_xof();
        reader.fill(&mut out);
        // The number first, so two objects never share bytes, however short.
        for (slot, byte) in out.iter_mut().zip(self.n.to_le_bytes()) {
            *slot = byte;
        }
        out
    }
    pub fn id(&self) -> ObjectId {
        ObjectId(Sha256::digest(self.bytes()).into())
    }
    pub fn manifest(&self) -> [u8; 7] {
        let digest = blake3::hash(&self.n.to_be_bytes());
        digest.as_bytes()[..7].try_into().unwrap()
    }
}

/// One engine: its (id, state) pairs in id order and the bytes it holds.
#[derive(Debug)]
pub struct Engine {
    pub entries: Vec<CompareEntry>,
    pub objects: BTreeMap<ObjectId, Invented>,
    /// Objects whose copy here is damaged at the source: every read gives other bytes.
    pub rotten: BTreeSet<ObjectId>,
    /// Chance in a million that one piece read gives a flipped byte.
    pub flaky_ppm: u64,
    pub flips: Flip<u64>,
    snapshot: [u8; 32],
}

impl Engine {
    pub fn new(mut entries: Vec<CompareEntry>, objects: BTreeMap<ObjectId, Invented>) -> Engine {
        entries.sort();
        entries.dedup_by_key(|entry| entry.object);
        let mut engine = Engine {
            entries,
            objects,
            rotten: BTreeSet::new(),
            flaky_ppm: 0,
            flips: Flip::new(1),
            snapshot: [0; 32],
        };
        engine.refresh();
        engine
    }

    /// Computes the snapshot digest again after a change.
    pub fn refresh(&mut self) {
        let mut hasher = blake3::Hasher::new();
        for entry in &self.entries {
            hasher.update(&to_bytes(entry));
        }
        self.snapshot = *hasher.finalize().as_bytes();
    }

    /// Takes in an object pulled and verified: held from now on.
    pub fn take_in(&mut self, object: ObjectId, invented: Invented, manifest: [u8; 7]) {
        let entry = CompareEntry {
            object,
            state: CompareState {
                manifest,
                presence: Presence::Held,
            },
        };
        match self.entries.binary_search_by_key(&object, |e| e.object) {
            Ok(at) => self.entries[at] = entry,
            Err(at) => self.entries.insert(at, entry),
        }
        self.objects.insert(object, invented);
    }

    pub fn entry(&self, object: &ObjectId) -> Option<CompareEntry> {
        self.entries
            .binary_search_by_key(object, |e| e.object)
            .ok()
            .map(|at| self.entries[at])
    }
}

impl ElementSource for Engine {
    fn snapshot(&self) -> [u8; 32] {
        self.snapshot
    }
    fn visit(&self, part: Part, visitor: &mut dyn FnMut(&CompareEntry)) {
        let (low, high) = part_bounds(part);
        let start = self.entries.partition_point(|e| e.object.0 < low);
        let end = self.entries.partition_point(|e| e.object.0 <= high);
        for entry in &self.entries[start..end.max(start)] {
            visitor(entry);
        }
    }
}

/// The lowest and highest id of a part.
fn part_bounds(part: Part) -> ([u8; 32], [u8; 32]) {
    if part.bits == 0 {
        return ([0; 32], [0xff; 32]);
    }
    let shift = 32 - u32::from(part.bits);
    let low_prefix = part.value << shift;
    let high_prefix = low_prefix | ((1_u32 << shift) - 1);
    let mut low = [0_u8; 32];
    let mut high = [0xff_u8; 32];
    low[..4].copy_from_slice(&low_prefix.to_be_bytes());
    high[..4].copy_from_slice(&high_prefix.to_be_bytes());
    (low, high)
}

impl ObjectSource for Engine {
    fn size(&self, object: &ObjectId) -> Option<u64> {
        let held = self.entry(object)?.state.presence == Presence::Held;
        held.then(|| self.objects.get(object).map(|o| u64::from(o.size)))?
    }
    fn read(&self, object: &ObjectId, offset: u64, length: u32) -> Option<Vec<u8>> {
        let bytes = self.objects.get(object)?.bytes();
        let start = offset as usize;
        let mut out = bytes.get(start..start + length as usize)?.to_vec();
        let mut rng = Rng(self.flips.get());
        let flaky = rng.ppm(self.flaky_ppm);
        self.flips.set(rng.0);
        if self.rotten.contains(object) && start == 0 && !out.is_empty() {
            out[0] ^= 0x20;
        }
        if flaky && !out.is_empty() {
            let at = (rng.next() as usize) % out.len();
            out[at] ^= 0x20;
        }
        Some(out)
    }
}

/// What the two engines hold, by kind of difference.
#[derive(Clone, Copy, Debug, Default)]
pub struct Overlap {
    /// Objects both hold alike.
    pub common: u64,
    /// Only the teller (A) holds them.
    pub only_a: u64,
    /// Only the asker (B) holds them.
    pub only_b: u64,
    /// Both know them; A holds them, B lost its copies.
    pub lacking_b: u64,
    /// Both hold them with different manifests.
    pub conflicts: u64,
    /// The largest size of an object that may move.
    pub size_max: u32,
    /// The size of the common objects.
    pub common_size: u32,
}

impl Overlap {
    pub fn differences(&self) -> u64 {
        self.only_a + self.only_b + 2 * (self.lacking_b + self.conflicts)
    }
}

fn entry_of(invented: &Invented, manifest: [u8; 7], presence: Presence) -> CompareEntry {
    CompareEntry {
        object: invented.id(),
        state: CompareState { manifest, presence },
    }
}

/// Two engines (A tells, B asks) with the overlap asked, drawn from `seed`.
pub fn engines(seed: u64, overlap: Overlap) -> (Engine, Engine) {
    let mut rng = Rng(seed);
    let mut a = (Vec::new(), BTreeMap::new());
    let mut b = (Vec::new(), BTreeMap::new());
    let base = seed.wrapping_mul(1_000_003) << 24;
    let mut n = base;
    let mut next = |size: u32| {
        n += 1;
        Invented { n, size }
    };
    for _ in 0..overlap.common {
        let o = next(overlap.common_size);
        let e = entry_of(&o, o.manifest(), Presence::Held);
        a.0.push(e);
        b.0.push(e);
    }
    let mut sized = |rng: &mut Rng| next(8 + rng.below(u64::from(overlap.size_max)) as u32);
    for _ in 0..overlap.only_a {
        let o = sized(&mut rng);
        a.0.push(entry_of(&o, o.manifest(), Presence::Held));
        a.1.insert(o.id(), o);
    }
    for _ in 0..overlap.only_b {
        let o = sized(&mut rng);
        b.0.push(entry_of(&o, o.manifest(), Presence::Held));
        b.1.insert(o.id(), o);
    }
    for _ in 0..overlap.lacking_b {
        let o = sized(&mut rng);
        a.0.push(entry_of(&o, o.manifest(), Presence::Held));
        a.1.insert(o.id(), o);
        b.0.push(entry_of(&o, o.manifest(), Presence::Lacking));
    }
    for _ in 0..overlap.conflicts {
        let o = sized(&mut rng);
        let mut other = o.manifest();
        other[0] ^= 0xff;
        a.0.push(entry_of(&o, o.manifest(), Presence::Held));
        b.0.push(entry_of(&o, other, Presence::Held));
    }
    (Engine::new(a.0, a.1), Engine::new(b.0, b.1))
}

/// The true symmetric difference, from B's side.
pub fn true_difference(a: &Engine, b: &Engine) -> BTreeSet<Found> {
    let sa: BTreeSet<CompareEntry> = a.entries.iter().copied().collect();
    let sb: BTreeSet<CompareEntry> = b.entries.iter().copied().collect();
    let there = sa.difference(&sb).map(|e| Found {
        entry: *e,
        side: Side::There,
    });
    let here = sb.difference(&sa).map(|e| Found {
        entry: *e,
        side: Side::Here,
    });
    there.chain(here).collect()
}

/// The faults of a line.
#[derive(Clone, Copy, Debug, Default)]
pub struct Faults {
    pub drop_ppm: u64,
    pub repeat_ppm: u64,
    pub damage_ppm: u64,
    /// A piece's bytes are changed and the frame tagged again: a lying sender.
    pub forge_ppm: u64,
    pub delay_min_ms: u64,
    pub delay_max_ms: u64,
    /// Bytes per millisecond; 0 for no limit.
    pub bytes_per_ms: u64,
    /// The line is cut for `cut_ms` in every `cut_every_ms`.
    pub cut_every_ms: u64,
    pub cut_ms: u64,
}

impl Faults {
    pub fn calm() -> Faults {
        Faults {
            delay_min_ms: 5,
            delay_max_ms: 5,
            ..Faults::default()
        }
    }

    pub fn of_seed(seed: u64) -> Faults {
        let mut rng = Rng(seed ^ 0xfa17);
        Faults {
            drop_ppm: rng.below(150_000),
            repeat_ppm: rng.below(100_000),
            damage_ppm: rng.below(50_000),
            forge_ppm: rng.below(20_000),
            delay_min_ms: 5 + rng.below(50),
            delay_max_ms: 60 + rng.below(400),
            bytes_per_ms: 200 + rng.below(4_000),
            cut_every_ms: 3_000 + rng.below(20_000),
            cut_ms: 200 + rng.below(3_000),
        }
    }
}

/// One direction of the line.
#[derive(Debug)]
pub struct Line {
    pub faults: Faults,
    rng: Rng,
    queue: BTreeMap<(u64, u64), Vec<u8>>,
    busy_until: u64,
    seq: u64,
    /// Bytes put on the line by the sender, repeats by the line not counted.
    pub bytes: u64,
    pub frames: u64,
    pub dropped: u64,
    pub repeated: u64,
    pub damaged: u64,
    pub forged: u64,
    pub cut: u64,
    /// Every frame sent, in order: the same seed must give the same bytes.
    log: blake3::Hasher,
}

impl Line {
    pub fn new(faults: Faults, seed: u64) -> Line {
        Line {
            faults,
            rng: Rng(seed),
            queue: BTreeMap::new(),
            busy_until: 0,
            seq: 0,
            bytes: 0,
            frames: 0,
            dropped: 0,
            repeated: 0,
            damaged: 0,
            forged: 0,
            cut: 0,
            log: blake3::Hasher::new(),
        }
    }

    pub fn is_cut(&self, at: u64) -> bool {
        self.faults.cut_every_ms > 0 && at % self.faults.cut_every_ms < self.faults.cut_ms
    }

    pub fn send(&mut self, now: u64, frame: &Frame) {
        let mut bytes = encode(frame);
        self.log.update(&now.to_le_bytes());
        self.log.update(&bytes);
        self.bytes += bytes.len() as u64;
        self.frames += 1;
        let start = now.max(self.busy_until);
        let rate = self.faults.bytes_per_ms;
        self.busy_until = start + (bytes.len() as u64).checked_div(rate).unwrap_or(0);
        if self.is_cut(start) {
            self.cut += 1;
            return;
        }
        if self.rng.ppm(self.faults.drop_ppm) {
            self.dropped += 1;
            return;
        }
        if self.rng.ppm(self.faults.forge_ppm) {
            if let Frame::Piece(mut piece) = frame.clone() {
                if !piece.bytes.is_empty() {
                    let at = self.rng.below(piece.bytes.len() as u64) as usize;
                    piece.bytes[at] ^= 0x01;
                    bytes = encode(&Frame::Piece(piece));
                    self.forged += 1;
                }
            }
        }
        if self.rng.ppm(self.faults.damage_ppm) {
            let at = self.rng.below(bytes.len() as u64) as usize;
            bytes[at] ^= 0x10;
            self.damaged += 1;
        }
        let copies = if self.rng.ppm(self.faults.repeat_ppm) {
            2
        } else {
            1
        };
        self.repeated += copies - 1;
        for _ in 0..copies {
            let spread = self
                .faults
                .delay_max_ms
                .saturating_sub(self.faults.delay_min_ms);
            let at = self.busy_until + self.faults.delay_min_ms + self.rng.below(spread + 1);
            self.seq += 1;
            self.queue.insert((at, self.seq), bytes.clone());
        }
    }

    /// The frames due by `now` that decode; damaged ones are dropped by their tag.
    pub fn take(&mut self, now: u64) -> Vec<Frame> {
        let later = self.queue.split_off(&(now + 1, 0));
        let due = std::mem::replace(&mut self.queue, later);
        due.into_values()
            .filter_map(|bytes| decode(&bytes).ok())
            .collect()
    }

    /// The digest of every frame sent and when.
    pub fn trace(&self) -> [u8; 32] {
        *self.log.finalize().as_bytes()
    }

    pub fn is_idle(&self) -> bool {
        self.queue.is_empty()
    }
}

/// What a comparison over a line measured.
#[derive(Clone, Copy, Debug, Default)]
pub struct CompareReport {
    pub stats: CompareStats,
    pub teller: TellerStats,
    pub bytes_ab: u64,
    pub bytes_ba: u64,
    pub elapsed_ms: u64,
    pub trace: [u8; 32],
}

pub const TICK_MS: u64 = 5;

/// Runs a comparison of B (asks) against A (tells) over two lines.
pub fn compare_over(
    a: &Engine,
    b: &Engine,
    (faults, seed): (Faults, u64),
    config: CompareConfig,
) -> (Asker, CompareReport) {
    let mut asker = Asker::new(config, seed.wrapping_mul(7) | 1);
    let mut teller = Teller::default();
    let mut ab = Line::new(faults, seed ^ 0xab);
    let mut ba = Line::new(faults, seed ^ 0xba);
    let mut now = 0;
    while asker.end().is_none() {
        assert!(now < 20_000_000, "comparison did not end (seed {seed})");
        if let Some(want) = asker.poll(now, b) {
            ab.send(now, &Frame::Want(want));
        }
        for frame in ab.take(now) {
            if let Frame::Want(want) = frame {
                for symbols in teller.answer(&want, a, config.block_max) {
                    ba.send(now, &Frame::Symbols(symbols));
                }
            }
        }
        for frame in ba.take(now) {
            if let Frame::Symbols(symbols) = frame {
                asker.on_symbols(&symbols);
            }
        }
        now += TICK_MS;
    }
    let report = CompareReport {
        stats: asker.stats(),
        teller: teller.stats(),
        bytes_ab: ab.bytes,
        bytes_ba: ba.bytes,
        elapsed_ms: now,
        trace: *blake3::hash(&[ab.trace(), ba.trace()].concat()).as_bytes(),
    };
    (asker, report)
}

/// What the transfers over a line measured.
#[derive(Clone, Copy, Debug, Default)]
pub struct TransferReport {
    pub accepted: u64,
    pub rejected: u64,
    pub no_such: u64,
    pub needed_bytes: u64,
    pub piece_bytes_sent: u64,
    pub pieces_sent: u64,
    pub replays_refused: u64,
    pub pieces_refused: u64,
    pub asked_again: u64,
    pub bytes_on_line: u64,
    pub elapsed_ms: u64,
    /// Bytes written by verified pieces that differ from the object's true bytes.
    pub unverified_bytes_written: u64,
    pub trace: [u8; 32],
}

/// Pulls `objects` from `from` into `into` over two lines, at most `parallel` at once; an
/// object rejected is tried again up to `tries` times.
pub fn pull_over(
    from: &Engine,
    into: &mut Engine,
    objects: &[ObjectId],
    (faults, seed): (Faults, u64),
    (config, parallel, tries): (TransferConfig, usize, u32),
) -> TransferReport {
    let mut report = TransferReport::default();
    let mut server = Server::new(config);
    let mut out = Line::new(faults, seed ^ 0x0e);
    let mut back = Line::new(faults, seed ^ 0xb0);
    let mut waiting: Vec<(ObjectId, u32)> = objects.iter().rev().map(|o| (*o, 0)).collect();
    let mut active: Vec<(Puller, Vec<u8>, u32)> = Vec::new();
    let mut requests = 0_u64;
    let mut now = 0_u64;
    for object in objects {
        report.needed_bytes += from.objects.get(object).map_or(0, |o| u64::from(o.size));
    }
    while !waiting.is_empty() || !active.is_empty() {
        assert!(now < 20_000_000, "transfers did not end (seed {seed})");
        while active.len() < parallel {
            let Some((object, tried)) = waiting.pop() else {
                break;
            };
            active.push((Puller::new(object, config), Vec::new(), tried));
        }
        for (puller, _, _) in &mut active {
            for frame in puller.poll(now, &mut requests) {
                out.send(now, &frame);
            }
        }
        for frame in out.take(now) {
            for answer in server.on_frame(&frame, from) {
                back.send(now, &answer);
            }
        }
        for frame in back.take(now) {
            for (puller, file, _) in &mut active {
                for effect in puller.on_frame(&frame) {
                    apply(effect, file, from, puller.object(), &mut report);
                }
            }
        }
        let mut still = Vec::new();
        for (puller, file, tried) in active.drain(..) {
            match puller.verdict() {
                None => still.push((puller, file, tried)),
                Some(verdict) => {
                    let stats = puller.stats();
                    report.pieces_refused += stats.pieces_refused;
                    report.asked_again += stats.asked_again;
                    finish(verdict, puller.object(), file, from, into, &mut report);
                    if matches!(verdict, Verdict::Rejected(_)) && tried + 1 < tries {
                        waiting.insert(0, (puller.object(), tried + 1));
                    }
                }
            }
        }
        active = still;
        now += TICK_MS;
    }
    let stats = server.stats();
    report.piece_bytes_sent = stats.piece_bytes_sent;
    report.pieces_sent = stats.pieces_sent;
    report.replays_refused = stats.replays_refused;
    report.bytes_on_line = out.bytes + back.bytes;
    report.elapsed_ms = now;
    report.trace = *blake3::hash(&[out.trace(), back.trace()].concat()).as_bytes();
    report
}

fn apply(
    effect: Effect,
    file: &mut Vec<u8>,
    from: &Engine,
    object: ObjectId,
    report: &mut TransferReport,
) {
    let Effect::Write { offset, bytes } = effect else {
        return;
    };
    assert_eq!(offset, file.len() as u64, "verified bytes come in order");
    if !from.rotten.contains(&object) {
        let truth = from.objects[&object].bytes();
        let at = offset as usize;
        let differ = truth[at..at + bytes.len()]
            .iter()
            .zip(&bytes)
            .filter(|(x, y)| x != y)
            .count();
        report.unverified_bytes_written += differ as u64;
    }
    file.extend_from_slice(&bytes);
}

fn finish(
    verdict: Verdict,
    object: ObjectId,
    file: Vec<u8>,
    from: &Engine,
    into: &mut Engine,
    report: &mut TransferReport,
) {
    match verdict {
        Verdict::Accepted => {
            let invented = from.objects[&object];
            assert_eq!(
                file,
                invented.bytes(),
                "an accepted object has its true bytes"
            );
            assert_eq!(ObjectId(Sha256::digest(&file).into()), object);
            let manifest = from.entry(&object).unwrap().state.manifest;
            into.take_in(object, invented, manifest);
            report.accepted += 1;
        }
        Verdict::NoSuch => report.no_such += 1,
        Verdict::Rejected(_) => report.rejected += 1,
    }
}
