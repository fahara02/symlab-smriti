//! The scheduler (guarantee 8): one cycle of turns in which each class has its share, the
//! classes interleaved, empty classes skipped. Within a class first in is first out. So an item
//! at position `k` of a queue whose class has share `s` in a cycle of `L` turns is served
//! within `ceil((k + 1) / s)` cycles: with `Q` slots, within `ceil(Q / s) × L` turns, whatever
//! new work arrives. New work goes first only within its share.

use crate::model::outcome::WorkClass;

/// The cycle of turns and where it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scheduler {
    cycle: Vec<WorkClass>,
    shares: [u64; 4],
    position: usize,
    turn: u64,
}

impl Scheduler {
    /// A cycle from the shares, in the order of `WorkClass::ALL`: round by round, each class
    /// takes a turn while it has share left, so the classes interleave.
    #[must_use]
    pub fn new(shares: [u64; 4]) -> Scheduler {
        let rounds = shares.iter().copied().max().unwrap_or(0);
        let mut cycle = Vec::new();
        for round in 0..rounds {
            for (class, share) in WorkClass::ALL.iter().zip(shares) {
                if share > round {
                    cycle.push(*class);
                }
            }
        }
        Scheduler {
            cycle,
            shares,
            position: 0,
            turn: 0,
        }
    }

    /// The turns served so far.
    #[must_use]
    pub fn turn(&self) -> u64 {
        self.turn
    }

    /// The class to serve next: the first class with work from where the cycle stands. One turn
    /// passes when a class is served.
    pub fn next(&mut self, has_work: &dyn Fn(WorkClass) -> bool) -> Option<WorkClass> {
        let length = self.cycle.len();
        for offset in 0..length {
            let index = self.position.saturating_add(offset).checked_rem(length)?;
            let class = *self.cycle.get(index)?;
            if has_work(class) {
                self.position = index.saturating_add(1).checked_rem(length).unwrap_or(0);
                self.turn = self.turn.saturating_add(1);
                return Some(class);
            }
        }
        None
    }

    /// The most turns an item of `class` waits in a queue of `capacity` slots.
    #[must_use]
    pub fn wait_bound_turns(&self, class: WorkClass, capacity: u64) -> u64 {
        let share = WorkClass::ALL
            .iter()
            .zip(self.shares)
            .find(|(each, _)| **each == class)
            .map_or(1, |(_, share)| share.max(1));
        let cycles = capacity.div_ceil(share);
        let length = u64::try_from(self.cycle.len()).unwrap_or(u64::MAX);
        cycles.saturating_mul(length)
    }
}

#[cfg(test)]
mod tests {
    use super::Scheduler;
    use crate::model::outcome::WorkClass;

    // covers: REQ-STARVE-001
    #[test]
    fn the_cycle_interleaves_the_classes_by_their_shares() {
        let mut scheduler = Scheduler::new([4, 2, 2, 1]);
        let served: Vec<WorkClass> = (0..9).filter_map(|_| scheduler.next(&|_| true)).collect();
        let checks = served
            .iter()
            .filter(|class| **class == WorkClass::Check)
            .count();
        let new = served
            .iter()
            .filter(|class| **class == WorkClass::New)
            .count();
        assert_eq!((checks, new), (1, 4));
        assert_eq!(scheduler.wait_bound_turns(WorkClass::Check, 3), 27);
    }
}
