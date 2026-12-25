//! The walk of one element through the coded cells, after Yang, Gilad and Alizadeh, "Practical
//! Rateless Set Reconciliation" (SIGCOMM 2024), with integer arithmetic only.
//!
//! An element lies in cell 0, and then in cells further and further apart: the chance that it
//! lies in cell `i` is about `1 / (1 + i / 2)`. The reference computes the next gap as
//! `ceil((last + 1.5) * (2^32 / sqrt(r + 1) - 1))` with floating point, from a 64-bit
//! pseudo-random `r`. Here the same gap is `ceil((2 last + 3) (2^32 - s) / (2 s))` with
//! `s = isqrt(r + 1)`, in 128-bit integers: both engines compute the same walk on every
//! machine, and no float is used.

/// The multiplier of the reference's generator.
const MULTIPLIER: u64 = 0xda94_2042_e4dd_58b5;
/// 2^32, the scale of the gap.
const SCALE: u128 = 1 << 32;

/// Where an element is in its walk through the cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walk {
    /// The generator's state; odd, so it never becomes zero.
    prng: u64,
    /// The cell the element lies in now. It saturates at `u64::MAX`, where the walk ends.
    index: u64,
}

impl Walk {
    /// A walk from cell 0, seeded by the element's digest.
    #[must_use]
    pub const fn new(seed: u64) -> Walk {
        Walk {
            prng: seed | 1,
            index: 0,
        }
    }

    /// The cell the element lies in now.
    #[must_use]
    pub const fn index(&self) -> u64 {
        self.index
    }

    /// Moves to the next cell the element lies in: always further, by at least one.
    pub fn advance(&mut self) {
        self.prng = self.prng.wrapping_mul(MULTIPLIER);
        let gap = gap(self.index, self.prng);
        self.index = self.index.saturating_add(gap);
    }

    /// Moves forward until the walk reaches `cell` or passes it.
    pub fn reach(&mut self, cell: u64) {
        while self.index < cell {
            self.advance();
        }
    }
}

/// The gap after cell `last` for the generator's output `r`; at least one.
fn gap(last: u64, r: u64) -> u64 {
    let root = u128::from(r).saturating_add(1).isqrt();
    let numerator = u128::from(last)
        .saturating_mul(2)
        .saturating_add(3)
        .saturating_mul(SCALE.saturating_sub(root));
    let denominator = root.saturating_mul(2).max(1);
    let gap = numerator.div_ceil(denominator);
    u64::try_from(gap).unwrap_or(u64::MAX).max(1)
}

#[cfg(test)]
#[allow(
    clippy::float_arithmetic,
    clippy::as_conversions,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;

    // covers: REQ-SYNC-001
    #[test]
    fn walks_start_at_cell_zero_and_thin_out_like_one_over_one_plus_half_i() {
        let mut hits = vec![0_u32; 1024];
        for seed in 0..20_000_u64 {
            let mut walk = Walk::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            assert_eq!(walk.index(), 0);
            while walk.index() < 1024 {
                hits[walk.index() as usize] += 1;
                let before = walk.index();
                walk.advance();
                assert!(walk.index() > before);
            }
        }
        assert_eq!(hits[0], 20_000);
        for cell in [1_usize, 10, 100, 1000] {
            let expected = 20_000.0 / (1.0 + cell as f64 / 2.0);
            let seen = f64::from(hits[cell]);
            assert!(
                (seen - expected).abs() < expected * 0.25 + 30.0,
                "cell {cell}: {seen} against {expected}"
            );
        }
    }

    // covers: REQ-SYNC-001
    #[test]
    fn a_walk_that_saturates_ends_at_the_last_cell() {
        let mut walk = Walk {
            prng: 1,
            index: u64::MAX - 1,
        };
        walk.advance();
        assert_eq!(walk.index(), u64::MAX);
        walk.advance();
        assert_eq!(walk.index(), u64::MAX);
    }
}
