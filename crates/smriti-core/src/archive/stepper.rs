//! The stepper: the context of one step. Events are numbered as they are made, wishes get their
//! ids and deadlines and are registered, and facts go to the journal's batch. If a rule breaks,
//! the step gives out nothing (guarantee 14).

use crate::archive::state::{Expect, InFlight, Owner, State};
use crate::base::fault::InternalFault;
use crate::base::hash::ChainHash;
use crate::base::units::{Seq, TimeMs, WishId};
use crate::model::defaults::PENDING_RECORDS_MAX;
use crate::model::event::{Event, EventKind};
use crate::model::fact::Fact;
use crate::model::outcome::{Answer, Failure};
use crate::model::settings::Settings;
use crate::model::step::Step;
use crate::model::wish::{Wish, WishKind};
use crate::plan::job::Entry;

/// The context of one step.
pub struct Stepper<'a> {
    /// The state.
    pub state: &'a mut State,
    /// The settings.
    pub settings: &'a Settings,
    /// The chain hash.
    pub hasher: &'a dyn ChainHash,
    /// What the step caused so far.
    pub step: Step,
    /// The first broken rule, if any.
    pub fault: Option<InternalFault>,
}

impl Stepper<'_> {
    /// The step's moment.
    #[must_use]
    pub fn now(&self) -> TimeMs {
        self.state.now
    }

    /// Numbers an event and keeps it for the step.
    pub fn emit(&mut self, kind: EventKind) {
        self.state.seq = Seq(self.state.seq.0.saturating_add(1));
        let event = Event {
            seq: self.state.seq,
            at: self.state.now,
            kind,
        };
        self.step.events.push(event);
    }

    /// Makes a wish with the usual deadline and registers who waits for it.
    pub fn wish(&mut self, kind: WishKind, owner: Owner, expect: Expect) -> WishId {
        let deadline = self.now().after(self.settings.wish_deadline());
        self.wish_until(kind, (owner, expect), deadline)
    }

    /// Makes a wish given up at `deadline`.
    pub fn wish_until(
        &mut self,
        kind: WishKind,
        (owner, expect): (Owner, Expect),
        deadline: TimeMs,
    ) -> WishId {
        self.state.wishes_made = self.state.wishes_made.saturating_add(1);
        let id = WishId {
            epoch: self.state.epoch,
            number: self.state.wishes_made,
        };
        let flight = InFlight {
            owner,
            expect,
            deadline,
        };
        let _replaced = self.state.flights.insert(id, flight);
        self.step.wishes.push(Wish { id, deadline, kind });
        id
    }

    /// Forgets a wish in flight: its answer is no longer wanted.
    pub fn forget(&mut self, wish: WishId) {
        if self.state.flights.remove(&wish).is_none() {
            return;
        }
        self.state.wishes_made = self.state.wishes_made.saturating_add(1);
        let id = WishId {
            epoch: self.state.epoch,
            number: self.state.wishes_made,
        };
        let deadline = self.now();
        let kind = WishKind::Forget { wish };
        self.step.wishes.push(Wish { id, deadline, kind });
    }

    /// Adds a fault of the world.
    pub fn failure(&mut self, failure: Failure) {
        self.step.failures.push(failure);
    }

    /// Sets the answer to the command.
    pub fn answer(&mut self, answer: Answer) {
        self.step.answer = answer;
    }

    /// True while the journal's batch has room for more facts.
    #[must_use]
    pub fn journal_has_room(&self) -> bool {
        let batch = self.settings.values().journal_batch_facts_max;
        self.state.chain.pending_count() < batch.saturating_mul(PENDING_RECORDS_MAX)
    }

    /// Adds a fact of a person's decision or a declaration. An object in the window learns it
    /// at once, so a hold stops a removal under way.
    pub fn fact(&mut self, fact: Fact) {
        if let Some(entry) = fact
            .object()
            .and_then(|object| self.state.window.get_mut(object))
        {
            entry.record.apply(&fact);
        }
        if let Some(entry) = fact
            .also_about()
            .and_then(|object| self.state.window.get_mut(object))
        {
            entry.record.apply(&fact);
        }
        self.state.chain.add(fact);
    }

    /// Adds a fact of the work on an object taken out of the window: the entry learns it at
    /// once and stays in the window until it is committed.
    pub fn fact_for(&mut self, entry: &mut Entry, fact: Fact) {
        entry.record.apply(&fact);
        entry.pending_facts = entry.pending_facts.saturating_add(1);
        self.state.chain.add(fact);
    }

    /// Records a broken rule unless `holds`; the first one counts.
    pub fn ensure(&mut self, holds: bool, rule: &'static str) {
        if !holds && self.fault.is_none() {
            self.fault = Some(InternalFault { rule });
        }
    }
}
