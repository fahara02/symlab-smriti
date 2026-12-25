//! The controller's turn order (guarantee 8), built as the core's scheduler is: one cycle in
//! which each class has its share of turns, the classes interleaved round by round, empty or
//! held classes skipped. Within a class first in is first out. An item at position `k` of a
//! queue whose class has share `s` in a cycle of `L` turns gets its turn within
//! `ceil((k + 1) / s)` cycles: with `Q` slots, within `ceil(Q / s) × L` turns, whatever new
//! work arrives. A turn is taken only when its ticket starts, so a ticket waiting for the
//! bandwidth cap keeps its class's turn.

use crate::class::Class;

/// The cycle of turns and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rota {
    cycle: Vec<Class>,
    shares: [u64; 5],
    position: usize,
    turns: u64,
}

impl Rota {
    /// A cycle from the shares, in the order of [`Class::ALL`].
    #[must_use]
    pub fn new(shares: [u64; 5]) -> Rota {
        let rounds = shares.iter().copied().max().unwrap_or(0);
        let mut cycle = Vec::new();
        for round in 0..rounds {
            for (class, share) in Class::ALL.iter().zip(shares) {
                if share > round {
                    cycle.push(*class);
                }
            }
        }
        Rota {
            cycle,
            shares,
            position: 0,
            turns: 0,
        }
    }

    /// Turns taken so far.
    #[must_use]
    pub fn turns(&self) -> u64 {
        self.turns
    }

    /// The length of the cycle.
    #[must_use]
    pub fn cycle_len(&self) -> u64 {
        u64::try_from(self.cycle.len()).unwrap_or(u64::MAX)
    }

    /// The class whose turn it is: the first class with work from where the cycle stands, and
    /// its slot in the cycle. Nothing moves until [`Rota::take`].
    #[must_use]
    pub fn peek(&self, has_work: &dyn Fn(Class) -> bool) -> Option<(usize, Class)> {
        let length = self.cycle.len();
        (0..length).find_map(|offset| {
            let index = self.position.saturating_add(offset).checked_rem(length)?;
            let class = *self.cycle.get(index)?;
            has_work(class).then_some((index, class))
        })
    }

    /// Takes the turn at slot `index` of the cycle: the next turn starts after it.
    pub fn take(&mut self, index: usize) {
        let length = self.cycle.len();
        self.position = index.saturating_add(1).checked_rem(length).unwrap_or(0);
        self.turns = self.turns.saturating_add(1);
    }

    /// The share of a class.
    #[must_use]
    pub fn share(&self, class: Class) -> u64 {
        self.shares.get(class.index()).copied().unwrap_or(1).max(1)
    }

    /// The most turns a ticket of `class` waits in a queue of `capacity` slots.
    #[must_use]
    pub fn wait_bound_turns(&self, class: Class, capacity: u64) -> u64 {
        let cycles = capacity.div_ceil(self.share(class));
        cycles.saturating_mul(self.cycle_len())
    }
}

#[cfg(test)]
mod tests {
    use super::Rota;
    use crate::class::Class;

    // covers: REQ-CONTROL-005
    #[test]
    fn the_cycle_interleaves_five_classes_by_their_shares() {
        let mut rota = Rota::new([4, 2, 2, 1, 1]);
        let mut served = Vec::new();
        for _ in 0..10 {
            let (index, class) = rota.peek(&|_| true).unwrap();
            rota.take(index);
            served.push(class);
        }
        let count = |wanted: Class| served.iter().filter(|class| **class == wanted).count();
        assert_eq!((count(Class::New), count(Class::Sync)), (4, 1));
        assert_eq!(served[..5], Class::ALL);
        assert_eq!(rota.wait_bound_turns(Class::Sync, 3), 30);
    }
}
