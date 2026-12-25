//! Comparison with another engine (DESIGN.md, "Compare with another engine"). Each engine offers
//! its index as (object id, state) pairs; the sync edge finds the pairs that differ, and the
//! core pulls the objects it lacks. A pulled object comes back as an offer like any other, so
//! the safe write, the receipt and every other guarantee apply to it unchanged.

use crate::base::hash::ChainHash;
use crate::base::ids::ObjectId;
use crate::base::units::DurationMs;
use crate::encoding::writer::{Encode, Encoder};
use crate::model::object::{CopyState, ObjectRecord};

/// The most objects one page of a comparison may name: the pulls in flight at once.
pub const COMPARE_PAGE_MAX: u32 = 64;
/// How long a comparison page may take before it is given up: a slow line with cuts.
pub const COMPARE_DEADLINE: DurationMs = DurationMs(3_600_000);
/// How long one pull may take before it is given up.
pub const PULL_DEADLINE: DurationMs = DurationMs(86_400_000);

/// Another engine, known by the UUID of its archive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId(pub [u8; 16]);

/// Whether an engine holds an object's bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Presence {
    /// At least one copy is verified: the bytes can be sent.
    Held,
    /// The object is known, but no copy is verified now (missing, damaged, set aside, or none
    /// written yet).
    Lacking,
    /// Every copy was removed by a recorded decision.
    Retired,
}

impl Presence {
    /// Its byte on the line.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Presence::Held => 1,
            Presence::Lacking => 2,
            Presence::Retired => 3,
        }
    }

    /// The presence of a byte; none for a byte no presence has.
    #[must_use]
    pub const fn from_code(code: u8) -> Option<Presence> {
        match code {
            1 => Some(Presence::Held),
            2 => Some(Presence::Lacking),
            3 => Some(Presence::Retired),
            _ => None,
        }
    }

    /// The presence an index record shows.
    #[must_use]
    pub fn of(record: &ObjectRecord) -> Presence {
        let verified = |state: CopyState| matches!(state, CopyState::Verified { .. });
        if record.copies.iter().any(|copy| verified(copy.state)) {
            return Presence::Held;
        }
        let removed = |state: CopyState| state == CopyState::Removed;
        let retired =
            !record.copies.is_empty() && record.copies.iter().all(|copy| removed(copy.state));
        if retired {
            Presence::Retired
        } else {
            Presence::Lacking
        }
    }
}

/// The state two engines compare for one object: a digest of its manifest (size, origin,
/// foreign digests) and its presence. Seven bytes of digest and one of presence: eight bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompareState {
    /// The first seven bytes of the chain hash of the manifest's canonical bytes.
    pub manifest: [u8; 7],
    /// Whether the engine holds the bytes.
    pub presence: Presence,
}

impl CompareState {
    /// Its eight bytes on the line: the manifest digest, then the presence.
    #[must_use]
    pub fn to_bytes(self) -> [u8; 8] {
        let mut out = [0_u8; 8];
        let code = [self.presence.code()];
        for (slot, byte) in out.iter_mut().zip(self.manifest.iter().chain(code.iter())) {
            *slot = *byte;
        }
        out
    }

    /// The state of eight bytes; none when the presence byte is not one.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 8]) -> Option<CompareState> {
        let mut manifest = [0_u8; 7];
        for (slot, byte) in manifest.iter_mut().zip(bytes.iter()) {
            *slot = *byte;
        }
        let presence = Presence::from_code(*bytes.last()?)?;
        Some(CompareState { manifest, presence })
    }
}

/// One (object id, state) pair of an engine's index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompareEntry {
    /// The object.
    pub object: ObjectId,
    /// Its state at this engine.
    pub state: CompareState,
}

/// The pair an index record gives. Two engines that agree on an object's manifest and both hold
/// it give equal pairs; a withdrawal, a hold or a copy's place are this engine's own business
/// and are not compared.
#[must_use]
pub fn compare_entry(record: &ObjectRecord, hasher: &dyn ChainHash) -> CompareEntry {
    let mut out = Encoder::new();
    record.size.encode(&mut out);
    out.option(record.derived_from.as_ref());
    out.list(&record.foreign);
    let digest = hasher.digest(out.bytes());
    let mut manifest = [0_u8; 7];
    for (slot, byte) in manifest.iter_mut().zip(digest.0.iter()) {
        *slot = *byte;
    }
    let state = CompareState {
        manifest,
        presence: Presence::of(record),
    };
    CompareEntry {
        object: record.object,
        state,
    }
}

/// What a comparison found, counted over the whole difference, from this engine's side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompareTally {
    /// Objects the other engine holds that this one does not know: these are pulled.
    pub missing_here: u64,
    /// Objects this engine holds that the other does not know.
    pub missing_there: u64,
    /// Objects both know, held there, with no verified copy here.
    pub lacking_here: u64,
    /// Objects both know, held here, with no verified copy there.
    pub lacking_there: u64,
    /// Objects both know whose manifests differ: a matter for a person, never for bytes.
    pub manifests_differ: u64,
}

impl Encode for PeerId {
    fn encode(&self, out: &mut Encoder) {
        out.fixed(&self.0);
    }
}

impl Encode for CompareTally {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.missing_here);
        out.u64(self.missing_there);
        out.u64(self.lacking_here);
        out.u64(self.lacking_there);
        out.u64(self.manifests_differ);
    }
}
