//! The chain hash, injected. The journal's records are chained by SHA-256, and the core checks
//! the chain itself while it merges journals, many records in one step. A wish and an answer per
//! record would split one merge or one commit over many steps; a pure function passed in keeps
//! every step whole and the core free of any crypto dependency. The host passes a real SHA-256;
//! the tests pass a stand-in.

use crate::base::ids::RecordHash;

/// A pure, deterministic hash of bytes into 32 bytes. The contract: the same bytes give the same
/// hash on every system, and finding two byte strings with one hash is not feasible. The host's
/// implementation is SHA-256.
pub trait ChainHash {
    /// The hash of `bytes`.
    fn digest(&self, bytes: &[u8]) -> RecordHash;
}
