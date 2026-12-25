//! # smriti-sync
//!
//! Two Smriti engines compare their indexes and move what one lacks, over a slow line that
//! drops, repeats, reorders and cuts. Sans IO: the caller carries frames and reads its own
//! index and files; this crate decides.
//!
//! - **Comparison** by rateless IBLT (Yang, Gilad and Alizadeh, SIGCOMM 2024) over the core's
//!   (object id, state) pairs (`smriti_core::compare_entry`). The asker wants coded cells
//!   until the difference decodes: the cells on the line grow with the difference, not with
//!   the archive. Both sets are read in passes, never held. The asker holds at most its budget
//!   of cells; a larger difference splits the id space in halves.
//! - **Transfer** of each missing object: pieces verified with BLAKE3 against a piece tree's
//!   root before a byte is taken, written in order, and the whole checked by SHA-256 against
//!   the object id. A cut costs the pieces in flight only; a verified piece is never asked
//!   again and a repeated request is never answered twice.
//! - **Stops** are typed: every way a sync can stop is a `SyncStop`, with its `PathForward`
//!   (retry, resume from a piece, give up, ask a person). Nothing panics; no error is a string.
//! - **Deterministic**: no clock, no randomness, no hash map; the same two sets and the same
//!   frames give the same frames back, byte for byte.
//!
//! ```
//! use smriti_sync::*;
//! use smriti_core::{CompareEntry, CompareState, ObjectId, Presence};
//!
//! struct Set(Vec<CompareEntry>);
//! impl ElementSource for Set {
//!     fn snapshot(&self) -> [u8; 32] { [self.0.len() as u8; 32] }
//!     fn visit(&self, _: Part, visitor: &mut dyn FnMut(&CompareEntry)) {
//!         self.0.iter().for_each(|entry| visitor(entry));
//!     }
//! }
//! let entry = |n: u8| CompareEntry {
//!     object: ObjectId([n; 32]),
//!     state: CompareState { manifest: [n; 7], presence: Presence::Held },
//! };
//! let here = Set((1..=50).map(entry).collect());
//! let there = Set((3..=52).map(entry).collect());
//! let (mut asker, mut teller) = (Asker::new(CompareConfig::default(), 1), Teller::default());
//! while asker.end().is_none() {
//!     let want = asker.poll(0, &here).expect("a want");
//!     for symbols in teller.answer(&want, &there, 4096) {
//!         asker.on_symbols(&symbols);
//!     }
//! }
//! let difference = classify(asker.found());
//! assert_eq!(difference.missing_here, vec![ObjectId([51; 32]), ObjectId([52; 32])]);
//! assert_eq!(difference.missing_there, vec![ObjectId([1; 32]), ObjectId([2; 32])]);
//! ```

#![forbid(unsafe_code)]

mod cell;
mod classify;
mod coding;
mod compare;
mod element;
mod mapping;
mod peel;
mod replay;
mod stop;
mod transfer;
mod tree;
mod wire;
mod wire_reader;

pub use cell::{Cell, Side};
pub use classify::{Difference, classify};
pub use coding::{ElementSource, Range, code_range};
pub use compare::{Asker, CompareConfig, CompareEnd, CompareStats, Teller, TellerStats};
pub use element::{
    Digests, ELEMENT_BYTES, ElementBytes, PART_BITS_MAX, Part, SessionKey, from_bytes, to_bytes,
};
pub use mapping::Walk;
pub use peel::{Found, Peeler};
pub use replay::ReplayWindow;
pub use stop::{PathForward, SyncStop};
pub use transfer::{
    Effect, ObjectSource, PullStats, Puller, Rejection, Server, ServerStats, TransferConfig,
    Verdict,
};
pub use tree::{Digest, Shape, Tree, leaf, node, root, top_from_proof};
pub use wire::{
    Ask, FRAME_CELLS_MAX, Frame, Header, PIECE_BYTES_MAX, PROOF_MAX, Piece, Symbols, Want,
    WireError, decode, encode, seal,
};
