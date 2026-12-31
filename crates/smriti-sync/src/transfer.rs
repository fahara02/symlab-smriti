//! The transfer of one object, sans IO. The receiver opens the object, learns its size, piece
//! size and root, and asks for pieces a window at a time. Each piece is checked against the
//! root before a byte of it is taken; verified pieces are written in order and hashed whole
//! with SHA-256, and the object is accepted only when that hash is its id. A cut costs only the
//! pieces in flight: the receiver keeps what it verified and asks for the rest. A piece already
//! verified is never asked again, and the sender never answers the same request twice.

use std::collections::BTreeMap;

use sha2::{Digest as _, Sha256};
use smriti_core::ObjectId;

use crate::replay::ReplayWindow;
use crate::stop::SyncStop;
use crate::tree::{Shape, Tree, leaf, root, top_from_proof};
use crate::wire::{Ask, Frame, Header, PIECE_BYTES_MAX, Piece};

/// The limits of a transfer, the same on both sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransferConfig {
    /// The smallest piece.
    pub piece_min: u32,
    /// The largest piece.
    pub piece_max: u32,
    /// The most pieces of one object.
    pub pieces_max: u32,
    /// Pieces asked and not yet written, at most.
    pub window: u32,
    /// Pieces not come after this long are asked again.
    pub resend_after_ms: u64,
    /// Pieces that fail their proof before the receiver gives up.
    pub bad_pieces_max: u32,
    /// Outboard trees the sender keeps.
    pub trees_max: usize,
}

impl Default for TransferConfig {
    fn default() -> TransferConfig {
        TransferConfig {
            piece_min: 16 * 1024,
            piece_max: PIECE_BYTES_MAX,
            pieces_max: 1 << 16,
            window: 8,
            resend_after_ms: 2_000,
            bad_pieces_max: 16,
            trees_max: 4,
        }
    }
}

impl TransferConfig {
    /// The shape of an object of `size` bytes under these limits.
    #[must_use]
    pub fn shape(&self, size: u64) -> Option<Shape> {
        Shape::of(size, (self.piece_min, self.piece_max, self.pieces_max))
    }
}

/// Where the sender reads objects: its own places.
pub trait ObjectSource {
    /// The size of the object, if held.
    fn size(&self, object: &ObjectId) -> Option<u64>;
    /// `length` bytes from `offset`, if they can be read.
    fn read(&self, object: &ObjectId, offset: u64, length: u32) -> Option<Vec<u8>>;
}

/// One object's outboard tree at the sender.
#[derive(Clone, Debug)]
struct Outboard {
    /// The object.
    object: ObjectId,
    /// Its shape.
    shape: Shape,
    /// Its tree.
    tree: Tree,
    /// Its root.
    root: [u8; 32],
}

/// What the sender counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// Pieces sent.
    pub pieces_sent: u64,
    /// Bytes of pieces sent.
    pub piece_bytes_sent: u64,
    /// Requests not served because they were seen before or too old.
    pub replays_refused: u64,
    /// Trees built.
    pub trees_built: u64,
}

/// The sending side.
#[derive(Clone, Debug)]
pub struct Server {
    /// The limits.
    config: TransferConfig,
    /// The trees kept, the newest last.
    trees: Vec<Outboard>,
    /// Requests seen.
    replay: ReplayWindow,
    /// The counts.
    stats: ServerStats,
}

impl Server {
    /// A sender with these limits.
    #[must_use]
    pub fn new(config: TransferConfig) -> Server {
        Server {
            config,
            trees: Vec::new(),
            replay: ReplayWindow::default(),
            stats: ServerStats::default(),
        }
    }

    /// The counts.
    #[must_use]
    pub fn stats(&self) -> ServerStats {
        self.stats
    }

    /// The frames that answer `frame`; none for a frame that is not a request or was seen.
    pub fn on_frame(&mut self, frame: &Frame, source: &dyn ObjectSource) -> Vec<Frame> {
        let (request, object) = match frame {
            Frame::Open { request, object } => (*request, *object),
            Frame::Ask(ask) => (ask.request, ask.object),
            Frame::Want(_)
            | Frame::Symbols(_)
            | Frame::Header(_)
            | Frame::NoSuch { .. }
            | Frame::Piece(_) => return Vec::new(),
        };
        if !self.replay.accept(request) {
            self.stats.replays_refused = self.stats.replays_refused.saturating_add(1);
            return Vec::new();
        }
        let Some(at) = self.outboard(&object, source) else {
            return vec![Frame::NoSuch { request, object }];
        };
        match frame {
            Frame::Ask(ask) => self.pieces(at, ask, source),
            Frame::Open { .. }
            | Frame::Want(_)
            | Frame::Symbols(_)
            | Frame::Header(_)
            | Frame::NoSuch { .. }
            | Frame::Piece(_) => self.header(at, request),
        }
    }

    /// The header of the outboard at `at`.
    fn header(&self, at: usize, request: u64) -> Vec<Frame> {
        self.trees
            .get(at)
            .map(|outboard| {
                Frame::Header(Header {
                    request,
                    object: outboard.object,
                    size: outboard.shape.size,
                    piece_size: outboard.shape.piece_size,
                    root: outboard.root,
                })
            })
            .into_iter()
            .collect()
    }

    /// The pieces asked, at most a window of them, each with its proof.
    fn pieces(&mut self, at: usize, ask: &Ask, source: &dyn ObjectSource) -> Vec<Frame> {
        let Some(outboard) = self.trees.get(at) else {
            return Vec::new();
        };
        let mut frames = Vec::new();
        let mut stale = false;
        let count = ask.count.min(self.config.window);
        for index in (ask.first..).take(usize::try_from(count).unwrap_or(0)) {
            let Some((offset, length)) = outboard.shape.piece(index) else {
                break;
            };
            let Some(bytes) = source.read(&ask.object, offset, length) else {
                break;
            };
            if outboard.tree.leaf(index) != Some(leaf(index, &bytes)) {
                // The place gave other bytes than when the tree was built: one of the two
                // reads was wrong. The tree is dropped and built again at the next request.
                stale = true;
                break;
            }
            self.stats.pieces_sent = self.stats.pieces_sent.saturating_add(1);
            let sent = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            self.stats.piece_bytes_sent = self.stats.piece_bytes_sent.saturating_add(sent);
            frames.push(Frame::Piece(Piece {
                request: ask.request,
                object: ask.object,
                index,
                bytes,
                proof: outboard.tree.proof(index),
            }));
        }
        if stale && at < self.trees.len() {
            let _dropped = self.trees.remove(at);
        }
        frames
    }

    /// The position of the object's outboard tree, built from one read of it when not kept.
    fn outboard(&mut self, object: &ObjectId, source: &dyn ObjectSource) -> Option<usize> {
        if let Some(at) = self.trees.iter().position(|kept| kept.object == *object) {
            return Some(at);
        }
        let shape = self.config.shape(source.size(object)?)?;
        let mut leaves = Vec::new();
        for index in 0..shape.pieces {
            let (offset, length) = shape.piece(index)?;
            leaves.push(leaf(index, &source.read(object, offset, length)?));
        }
        let tree = Tree::build(leaves);
        let root = root(object, &shape, &tree.top());
        if self.trees.len() >= self.config.trees_max.max(1) {
            let _oldest = self.trees.remove(0);
        }
        self.trees.push(Outboard {
            object: *object,
            shape,
            tree,
            root,
        });
        self.stats.trees_built = self.stats.trees_built.saturating_add(1);
        Some(self.trees.len().saturating_sub(1))
    }
}

/// Why a transfer was given up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The header's piece size is not the one the limits give for its size.
    BadHeader,
    /// Too many pieces failed their proof.
    BadPieces,
    /// The whole object does not hash to its id.
    WholeHash,
}

/// How a transfer ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every byte arrived, verified, and the whole hashes to the id.
    Accepted,
    /// The sender does not hold the object.
    NoSuch,
    /// Given up; the bytes written are to be thrown away.
    Rejected(Rejection),
}

/// What the receiver's driver is to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Write verified bytes at `offset` of the temporary file; they come in order.
    Write {
        /// Where.
        offset: u64,
        /// The bytes.
        bytes: Vec<u8>,
    },
    /// A piece failed its proof and will be asked again (`SyncStop::BadPiece`).
    Stop(SyncStop),
    /// The transfer ended.
    End(Verdict),
}

/// What the receiver counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PullStats {
    /// Bytes of pieces verified and taken.
    pub bytes_taken: u64,
    /// Pieces that failed their proof or their length.
    pub pieces_refused: u64,
    /// Pieces asked, first times.
    pub asked: u64,
    /// Pieces asked again after they did not come.
    pub asked_again: u64,
}

/// The receiver's state of a fetch under way.
struct Fetch {
    /// The header.
    header: Header,
    /// The shape.
    shape: Shape,
    /// SHA-256 of the pieces written.
    whole: Sha256,
    /// Pieces written, in order.
    written: u32,
    /// Verified pieces not yet written.
    ahead: BTreeMap<u32, Vec<u8>>,
    /// Pieces asked, with when.
    asked: BTreeMap<u32, u64>,
    /// Pieces that failed.
    bad: u32,
}

/// Where a pull is.
enum Stage {
    /// Waiting for the header; when it was last asked.
    Opening(Option<u64>),
    /// Fetching pieces.
    Fetching(Box<Fetch>),
    /// Ended.
    Ended(Verdict),
}

/// The receiving side of one object.
pub struct Puller {
    /// The object.
    object: ObjectId,
    /// The limits.
    config: TransferConfig,
    /// Where it is.
    stage: Stage,
    /// The counts.
    stats: PullStats,
}

/// The next request number.
fn next_request(requests: &mut u64) -> u64 {
    *requests = requests.saturating_add(1);
    *requests
}

impl Puller {
    /// A pull of `object` under these limits.
    #[must_use]
    pub fn new(object: ObjectId, config: TransferConfig) -> Puller {
        Puller {
            object,
            config,
            stage: Stage::Opening(None),
            stats: PullStats::default(),
        }
    }

    /// The object.
    #[must_use]
    pub fn object(&self) -> ObjectId {
        self.object
    }

    /// The verdict, once ended.
    #[must_use]
    pub fn verdict(&self) -> Option<Verdict> {
        match &self.stage {
            Stage::Ended(verdict) => Some(*verdict),
            Stage::Opening(_) | Stage::Fetching(_) => None,
        }
    }

    /// The counts.
    #[must_use]
    pub fn stats(&self) -> PullStats {
        self.stats
    }

    /// The frames to send now; request numbers come from `requests`, shared by every pull to
    /// one sender.
    pub fn poll(&mut self, now: u64, requests: &mut u64) -> Vec<Frame> {
        let wait = self.config.resend_after_ms;
        match &mut self.stage {
            Stage::Opening(asked) => {
                if asked.is_some_and(|at| now < at.saturating_add(wait)) {
                    return Vec::new();
                }
                *asked = Some(now);
                let request = next_request(requests);
                vec![Frame::Open {
                    request,
                    object: self.object,
                }]
            }
            Stage::Fetching(fetch) => {
                let again = fetch.expire(now, wait);
                self.stats.asked_again = self.stats.asked_again.saturating_add(again);
                let (frames, asked) = fetch.ask(self.object, (now, self.config.window), requests);
                self.stats.asked = self.stats.asked.saturating_add(asked);
                frames
            }
            Stage::Ended(_) => Vec::new(),
        }
    }

    /// Takes a frame from the sender; gives what to write, and the end.
    pub fn on_frame(&mut self, frame: &Frame) -> Vec<Effect> {
        match (frame, &self.stage) {
            (Frame::Header(header), Stage::Opening(_)) if header.object == self.object => {
                self.open(header)
            }
            (Frame::NoSuch { object, .. }, Stage::Opening(_)) if *object == self.object => {
                self.end(Verdict::NoSuch)
            }
            (Frame::Piece(piece), Stage::Fetching(_)) if piece.object == self.object => {
                self.take(piece)
            }
            _ => Vec::new(),
        }
    }

    /// The header came: checks its shape and starts fetching.
    fn open(&mut self, header: &Header) -> Vec<Effect> {
        let shape = self.config.shape(header.size);
        let Some(shape) = shape.filter(|shape| shape.piece_size == header.piece_size) else {
            return self.end(Verdict::Rejected(Rejection::BadHeader));
        };
        self.stage = Stage::Fetching(Box::new(Fetch {
            header: *header,
            shape,
            whole: Sha256::new(),
            written: 0,
            ahead: BTreeMap::new(),
            asked: BTreeMap::new(),
            bad: 0,
        }));
        Vec::new()
    }

    /// A piece came: verified and taken, or refused.
    fn take(&mut self, piece: &Piece) -> Vec<Effect> {
        let Stage::Fetching(fetch) = &mut self.stage else {
            return Vec::new();
        };
        if piece.index < fetch.written || fetch.ahead.contains_key(&piece.index) {
            return Vec::new();
        }
        let _asked = fetch.asked.remove(&piece.index);
        if !fetch.proves(self.object, piece) {
            fetch.bad = fetch.bad.saturating_add(1);
            self.stats.pieces_refused = self.stats.pieces_refused.saturating_add(1);
            if fetch.bad > self.config.bad_pieces_max {
                return self.end(Verdict::Rejected(Rejection::BadPieces));
            }
            let object = self.object;
            let verified = fetch.written;
            return vec![Effect::Stop(SyncStop::BadPiece { object, verified })];
        }
        let taken = u64::try_from(piece.bytes.len()).unwrap_or(u64::MAX);
        self.stats.bytes_taken = self.stats.bytes_taken.saturating_add(taken);
        let _replaced = fetch.ahead.insert(piece.index, piece.bytes.clone());
        let mut effects = fetch.write_in_order();
        if fetch.written >= fetch.shape.pieces {
            let digest = core::mem::take(&mut fetch.whole).finalize();
            let verdict = if digest.as_slice() == self.object.0.as_slice() {
                Verdict::Accepted
            } else {
                Verdict::Rejected(Rejection::WholeHash)
            };
            effects.extend(self.end(verdict));
        }
        effects
    }

    /// Ends the pull.
    fn end(&mut self, verdict: Verdict) -> Vec<Effect> {
        self.stage = Stage::Ended(verdict);
        vec![Effect::End(verdict)]
    }
}

impl Fetch {
    /// True when the piece has its length and proves against the root.
    fn proves(&self, object: ObjectId, piece: &Piece) -> bool {
        let Some((_, length)) = self.shape.piece(piece.index) else {
            return false;
        };
        if u32::try_from(piece.bytes.len()).ok() != Some(length) {
            return false;
        }
        let digest = leaf(piece.index, &piece.bytes);
        let place = (piece.index, self.shape.pieces);
        top_from_proof(digest, place, &piece.proof)
            .is_some_and(|top| root(&object, &self.shape, &top) == self.header.root)
    }

    /// Writes the verified pieces that follow the written ones, hashing them.
    fn write_in_order(&mut self) -> Vec<Effect> {
        let mut effects = Vec::new();
        while let Some(bytes) = self.ahead.remove(&self.written) {
            let offset = self
                .shape
                .piece(self.written)
                .map_or(0, |(offset, _)| offset);
            self.whole.update(&bytes);
            effects.push(Effect::Write { offset, bytes });
            self.written = self.written.saturating_add(1);
        }
        effects
    }

    /// Forgets asks that waited too long, so their pieces are asked again; how many.
    fn expire(&mut self, now: u64, wait: u64) -> u64 {
        let before = self.asked.len();
        self.asked.retain(|_, at| now < at.saturating_add(wait));
        u64::try_from(before.saturating_sub(self.asked.len())).unwrap_or(0)
    }

    /// Asks for the pieces in the window that are neither verified nor asked; the frames and
    /// how many pieces.
    fn ask(
        &mut self,
        object: ObjectId,
        (now, window): (u64, u32),
        requests: &mut u64,
    ) -> (Vec<Frame>, u64) {
        let end = self.written.saturating_add(window).min(self.shape.pieces);
        let wanted: Vec<u32> = (self.written..end)
            .filter(|index| !self.ahead.contains_key(index) && !self.asked.contains_key(index))
            .collect();
        let mut frames: Vec<Frame> = Vec::new();
        for index in &wanted {
            let _asked = self.asked.insert(*index, now);
            if let Some(Frame::Ask(last)) = frames.last_mut()
                && last.first.saturating_add(last.count) == *index
            {
                last.count = last.count.saturating_add(1);
                continue;
            }
            frames.push(Frame::Ask(Ask {
                request: next_request(requests),
                object,
                first: *index,
                count: 1,
            }));
        }
        (frames, u64::try_from(wanted.len()).unwrap_or(0))
    }
}
