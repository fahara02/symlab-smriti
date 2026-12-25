//! The piece tree of one object: BLAKE3 over fixed pieces, and a binary tree of their digests.
//! A piece comes with the digests of its siblings up the tree; the receiver checks it against
//! the root before taking a byte of it, and holds nothing but the root and the piece.
//!
//! Leaves, nodes and the root are hashed under distinct keys, so a leaf cannot pass for a node.
//! The root binds the object id, its size and its piece size. Where a level has an odd number
//! of digests, the last one goes up unchanged. The piece size is a power of two, chosen so an
//! object has at most `pieces_max` pieces: the sender's tree, and the proof, stay bounded.

use smriti_core::ObjectId;

/// The context of a leaf's key.
const LEAF_CONTEXT: &str = "smriti-sync 2026-12 piece leaf";
/// The context of a node's key.
const NODE_CONTEXT: &str = "smriti-sync 2026-12 piece node";
/// The context of the root's key.
const ROOT_CONTEXT: &str = "smriti-sync 2026-12 piece root";
/// The most levels a tree can have: 2^32 pieces.
const LEVELS_MAX: u32 = 33;

/// A digest in the tree.
pub type Digest = [u8; 32];

/// How an object is cut into pieces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    /// The object's size.
    pub size: u64,
    /// Every piece but the last has this size.
    pub piece_size: u32,
    /// How many pieces; one empty piece for an empty object.
    pub pieces: u32,
}

impl Shape {
    /// The shape of an object of `size` bytes: the smallest power-of-two piece size from
    /// `piece_min` on that gives at most `pieces_max` pieces; none when that passes `piece_max`.
    #[must_use]
    pub fn of(size: u64, (piece_min, piece_max, pieces_max): (u32, u32, u32)) -> Option<Shape> {
        let wanted = size.div_ceil(u64::from(pieces_max.max(1)));
        let piece = wanted
            .max(u64::from(piece_min.max(1)))
            .checked_next_power_of_two()?;
        let piece_size = u32::try_from(piece)
            .ok()
            .filter(|piece| *piece <= piece_max)?;
        let pieces = u32::try_from(size.div_ceil(piece).max(1)).ok()?;
        Some(Shape {
            size,
            piece_size,
            pieces,
        })
    }

    /// The offset and length of piece `index`; none past the last.
    #[must_use]
    pub fn piece(&self, index: u32) -> Option<(u64, u32)> {
        if index >= self.pieces {
            return None;
        }
        let offset = u64::from(index).checked_mul(u64::from(self.piece_size))?;
        let left = self.size.saturating_sub(offset);
        let length = u32::try_from(left.min(u64::from(self.piece_size))).ok()?;
        Some((offset, length))
    }
}

/// The digest of piece `index` with `bytes`.
#[must_use]
pub fn leaf(index: u32, bytes: &[u8]) -> Digest {
    let mut hasher = blake3::Hasher::new_derive_key(LEAF_CONTEXT);
    let _hasher = hasher.update(&index.to_le_bytes());
    let _hasher = hasher.update(bytes);
    *hasher.finalize().as_bytes()
}

/// The digest of two children.
#[must_use]
pub fn node(left: &Digest, right: &Digest) -> Digest {
    let mut hasher = blake3::Hasher::new_derive_key(NODE_CONTEXT);
    let _hasher = hasher.update(left);
    let _hasher = hasher.update(right);
    *hasher.finalize().as_bytes()
}

/// The root: the top digest bound to the object, its size and its piece size.
#[must_use]
pub fn root(object: &ObjectId, shape: &Shape, top: &Digest) -> Digest {
    let mut hasher = blake3::Hasher::new_derive_key(ROOT_CONTEXT);
    let _hasher = hasher.update(&object.0);
    let _hasher = hasher.update(&shape.size.to_le_bytes());
    let _hasher = hasher.update(&shape.piece_size.to_le_bytes());
    let _hasher = hasher.update(top);
    *hasher.finalize().as_bytes()
}

/// Every level of a tree, leaves first: the sender's outboard tree of one object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tree {
    /// The levels, leaves first, the top last.
    levels: Vec<Vec<Digest>>,
}

impl Tree {
    /// The tree over `leaves`.
    #[must_use]
    pub fn build(leaves: Vec<Digest>) -> Tree {
        let mut levels = vec![leaves];
        while let Some(below) = levels.last().filter(|level| level.len() > 1) {
            let above = below
                .chunks(2)
                .map(|pair| match pair {
                    [left, right] => node(left, right),
                    [single] => *single,
                    _ => [0; 32],
                })
                .collect();
            levels.push(above);
        }
        Tree { levels }
    }

    /// The top digest.
    #[must_use]
    pub fn top(&self) -> Digest {
        self.levels
            .last()
            .and_then(|level| level.first())
            .copied()
            .unwrap_or([0; 32])
    }

    /// The digest of piece `index`, if the tree has it.
    #[must_use]
    pub fn leaf(&self, index: u32) -> Option<Digest> {
        let position = usize::try_from(index).ok()?;
        self.levels.first()?.get(position).copied()
    }

    /// The siblings of piece `index` from the bottom up.
    #[must_use]
    pub fn proof(&self, index: u32) -> Vec<Digest> {
        let mut proof = Vec::new();
        let mut position = usize::try_from(index).unwrap_or(usize::MAX);
        for level in self.levels.iter().filter(|level| level.len() > 1) {
            if let Some(sibling) = level.get(position ^ 1) {
                proof.push(*sibling);
            }
            position = position.checked_shr(1).unwrap_or(0);
        }
        proof
    }
}

/// The top digest that piece `index` of `pieces`, with digest `leaf` and `proof`, leads to;
/// none when the proof has too few or too many digests.
#[must_use]
pub fn top_from_proof(
    leaf: Digest,
    (index, pieces): (u32, u32),
    proof: &[Digest],
) -> Option<Digest> {
    if index >= pieces {
        return None;
    }
    let mut state = (leaf, index, pieces);
    let mut siblings = proof.iter();
    for _ in 0..LEVELS_MAX {
        if state.2 <= 1 {
            break;
        }
        state = climb(state, &mut siblings)?;
    }
    siblings.next().is_none().then_some(state.0)
}

/// One level up: the digest with its sibling if it has one, its position and the level's count.
fn climb(
    (digest, position, count): (Digest, u32, u32),
    siblings: &mut core::slice::Iter<'_, Digest>,
) -> Option<(Digest, u32, u32)> {
    let digest = if (position ^ 1) < count {
        let sibling = siblings.next()?;
        if position & 1 == 0 {
            node(&digest, sibling)
        } else {
            node(sibling, &digest)
        }
    } else {
        digest
    };
    Some((
        digest,
        position.checked_shr(1).unwrap_or(0),
        count.div_ceil(2),
    ))
}

#[cfg(test)]
#[allow(clippy::as_conversions)]
mod tests {
    use super::*;

    // covers: REQ-SYNC-007
    #[test]
    fn every_piece_of_every_shape_proves_against_its_top_and_a_changed_one_does_not() {
        for pieces in 1_u32..=33 {
            let leaves: Vec<Digest> = (0..pieces).map(|i| leaf(i, &i.to_le_bytes())).collect();
            let tree = Tree::build(leaves.clone());
            for index in 0..pieces {
                let proof = tree.proof(index);
                let got = top_from_proof(leaves[index as usize], (index, pieces), &proof);
                assert_eq!(got, Some(tree.top()), "{index} of {pieces}");
                let wrong = leaf(index, b"other bytes");
                assert_ne!(
                    top_from_proof(wrong, (index, pieces), &proof),
                    Some(tree.top())
                );
                let mut long = proof.clone();
                long.push([7; 32]);
                assert_eq!(
                    top_from_proof(leaves[index as usize], (index, pieces), &long),
                    None
                );
            }
        }
    }

    // covers: REQ-SYNC-007
    #[test]
    fn shapes_keep_the_piece_count_bounded() {
        let limits = (1024, 1 << 24, 4096);
        let empty = Shape::of(0, limits).unwrap();
        assert_eq!((empty.pieces, empty.piece(0)), (1, Some((0, 0))));
        let small = Shape::of(5000, limits).unwrap();
        assert_eq!((small.piece_size, small.pieces), (1024, 5));
        assert_eq!(small.piece(4), Some((4096, 904)));
        assert_eq!(small.piece(5), None);
        let large = Shape::of(1 << 36, limits).unwrap();
        assert!(large.pieces <= 4096);
        assert_eq!(Shape::of((1 << 36) + 1, limits), None);
    }
}
