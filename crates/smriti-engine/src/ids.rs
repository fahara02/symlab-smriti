//! The same ids in the three crates' plain types, and SHA-256 as the journal's chain hash.

use smriti_core::{ChainHash, ObjectId, PlaceId, RecordHash};

/// SHA-256 as the chain hash of the journal.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sha256Chain;

impl ChainHash for Sha256Chain {
    fn digest(&self, bytes: &[u8]) -> RecordHash {
        RecordHash(smriti_store::sha256_bytes(bytes))
    }
}

/// The store's form of a place id.
pub fn store_place(id: PlaceId) -> smriti_store::PlaceId {
    smriti_store::PlaceId(id.0)
}

/// The layout's form of an object id.
pub fn layout_object(id: ObjectId) -> smriti_layout::ObjectId {
    smriti_layout::ObjectId(id.0)
}

/// The core's form of an object id.
pub fn core_object(id: smriti_layout::ObjectId) -> ObjectId {
    ObjectId(id.0)
}
