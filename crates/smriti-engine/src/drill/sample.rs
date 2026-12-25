//! The objects a drill restores: a deterministic sample drawn from a seed, or a list chosen by
//! a person. The same seed over the same objects gives the same sample, in the same order, on
//! every machine: each object's score is the SHA-256 of the seed and its id, and the lowest
//! scores are taken. Memory is bounded by the sample's size, whatever the archive's.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use smriti_layout::ObjectId;
use smriti_store::Sha256Bytes;

/// Which objects a drill restores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selection {
    /// `count` objects drawn from `seed`.
    Seeded {
        /// The seed.
        seed: u64,
        /// How many objects.
        count: u32,
    },
    /// These objects, in this order.
    Chosen(Vec<ObjectId>),
}

/// The object's score under `seed`.
pub fn score(seed: u64, object: &ObjectId) -> Sha256Bytes {
    let mut hasher = Sha256::new();
    hasher.update(b"smriti-drill-sample\n");
    hasher.update(seed.to_be_bytes());
    hasher.update(object.0);
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 32];
    for (slot, byte) in bytes.iter_mut().zip(digest.iter()) {
        *slot = *byte;
    }
    bytes
}

/// The objects `selection` takes from `candidates`, in drill order.
pub fn sample(selection: &Selection, candidates: impl Iterator<Item = ObjectId>) -> Vec<ObjectId> {
    match selection {
        Selection::Chosen(objects) => objects.clone(),
        Selection::Seeded { seed, count } => {
            let keep = usize::try_from(*count).unwrap_or(usize::MAX);
            let mut lowest: BTreeMap<(Sha256Bytes, ObjectId), ()> = BTreeMap::new();
            for object in candidates {
                let _new = lowest.insert((score(*seed, &object), object), ());
                if lowest.len() > keep {
                    let _highest = lowest.pop_last();
                }
            }
            lowest.into_keys().map(|(_score, object)| object).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn objects(count: u8) -> Vec<ObjectId> {
        (0..count).map(|at| ObjectId([at; 32])).collect()
    }

    // covers: REQ-DRILL-001
    #[test]
    fn the_same_seed_gives_the_same_sample_whatever_the_order() {
        let selection = Selection::Seeded { seed: 42, count: 5 };
        let forward = sample(&selection, objects(50).into_iter());
        let backward = sample(&selection, objects(50).into_iter().rev());
        assert_eq!(forward, backward);
        assert_eq!(forward.len(), 5);
        let other = sample(
            &Selection::Seeded { seed: 43, count: 5 },
            objects(50).into_iter(),
        );
        assert_ne!(forward, other);
        let all = sample(
            &Selection::Seeded { seed: 1, count: 99 },
            objects(3).into_iter(),
        );
        assert_eq!(all.len(), 3);
    }
}
