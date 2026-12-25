//! Governance in the simulator's mix: named holds set and released on objects, and removals at
//! the end of retention authorized as the engine would (no named hold, every copy reachable,
//! one approver) and approved place by place. Checked after every step: no removal wish is
//! given out for an object that a named hold covers, as the core knew it.

use std::collections::{BTreeMap, BTreeSet};

use smriti_core::*;

use super::world::World;

/// What the world knows of governance.
#[derive(Clone, Debug, Default)]
pub struct Governed {
    /// Named holds set (true) or released (false) as taken by the archive in this run (epoch),
    /// by object: the latest of each name.
    pub holds: BTreeMap<ObjectId, (u32, BTreeMap<HoldName, bool>)>,
    /// Objects whose removal at the end of retention was authorized: removed everywhere, so
    /// guarantee 5's witnesses and the final "never lost" check do not apply to them.
    pub disposed: BTreeSet<ObjectId>,
    /// Governance facts taken.
    pub taken: u64,
}

fn person() -> PersonId {
    PersonId::new("keeper-sim").expect("valid")
}

impl World {
    /// One random governance decision about `object`.
    pub fn govern_randomly(&mut self, object: ObjectId) {
        let name = HoldName::new(["h0", "h1", "h2"][self.rng.below(3) as usize]).expect("valid");
        let scope = HoldScope::Object(object);
        let by = person();
        let reason = Reason::new("simulated").expect("valid");
        let at = CalendarMs(self.now);
        let roll = self.rng.below(10);
        if roll < 4 {
            let fact = GovernanceFact::HoldSet {
                name: name.clone(),
                scope,
                by,
                reason,
                at,
            };
            if self.govern_step(fact) {
                self.note_hold(object, name, true);
            }
        } else if roll < 8 {
            let fact = GovernanceFact::HoldReleased {
                name: name.clone(),
                scope,
                by,
                reason,
                at,
            };
            if self.govern_step(fact) {
                self.note_hold(object, name, false);
            }
        } else {
            self.dispose(object);
        }
    }

    /// Notes a hold set or released as taken in this run.
    fn note_hold(&mut self, object: ObjectId, name: HoldName, set: bool) {
        let epoch = self.epoch;
        let entry = self.governed.holds.entry(object).or_default();
        if entry.0 != epoch {
            *entry = (epoch, BTreeMap::new());
        }
        entry.1.insert(name, set);
    }

    /// Steps a governance fact; true when taken.
    fn govern_step(&mut self, fact: GovernanceFact) -> bool {
        let step = self.step(Command::Govern(fact));
        let taken = step.answer == Answer::Taken;
        self.governed.taken += u64::from(taken);
        taken
    }

    /// The named holds on `object` as the core knows them: committed in the index, or taken
    /// in this run.
    pub fn named_holds(&self, object: ObjectId) -> BTreeSet<HoldName> {
        let mut names: BTreeSet<HoldName> = self
            .index
            .objects
            .get(&object)
            .map(|record| record.governance.holds.iter().cloned().collect())
            .unwrap_or_default();
        if let Some((epoch, taken)) = self.governed.holds.get(&object) {
            if *epoch == self.epoch {
                for (name, set) in taken {
                    if *set {
                        names.insert(name.clone());
                    } else {
                        names.remove(name);
                    }
                }
            }
        }
        names
    }

    /// Authorizes the removal of `object` everywhere and approves it place by place, when the
    /// engine would: no named hold, no open authorization, every copy at a reachable place that
    /// is not offline-only.
    fn dispose(&mut self, object: ObjectId) {
        let Some(record) = self.index.objects.get(&object).cloned() else {
            return;
        };
        let live: Vec<PlaceId> = record
            .copies
            .iter()
            .filter(|copy| copy.state != CopyState::Removed)
            .map(|copy| copy.place)
            .collect();
        let fit = |world: &World, place: &PlaceId| {
            world.store_index(*place).is_some_and(|index| {
                let store = &world.stores[index];
                store.reachable() && !store.spot.offline_only
            })
        };
        let all_fit = live.iter().all(|place| fit(self, place));
        let open =
            record.governance.authorization.is_some() || self.governed.disposed.contains(&object);
        if live.is_empty() || !all_fit || open || !self.named_holds(object).is_empty() {
            return;
        }
        let authorization = RemovalAuthorization {
            cause: RemovalCause::EndOfRetention,
            places: live.clone(),
            left: Vec::new(),
            approvers: vec![person()],
            unreachable_override: None,
            at: CalendarMs(self.now),
            purge_not_before: CalendarMs(self.now),
        };
        let fact = GovernanceFact::RemovalAuthorized {
            object,
            authorization,
        };
        if !self.govern_step(fact) {
            return;
        }
        self.governed.disposed.insert(object);
        let at = CalendarMs(self.now);
        if !self.govern_step(GovernanceFact::PurgeStarted { object, at }) {
            return;
        }
        for place in live {
            self.step(Command::Decide(Decision::ApproveRemoval { object, place }));
        }
    }

    /// No removal wish for an object a named hold covers.
    pub fn check_named_holds(&self, object: ObjectId) {
        let names = self.named_holds(object);
        assert!(
            names.is_empty(),
            "seed {}: removal of {object:?} asked while held by {names:?}",
            self.cfg.seed
        );
    }
}
