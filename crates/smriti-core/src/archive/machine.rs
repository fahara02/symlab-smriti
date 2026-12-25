//! The archive: open it from checked settings and the chain hash; then one command in, one step
//! out. A broken rule of the core's own ends this run only: the step that found it gives out
//! nothing, and every later command answers with the fault until the archive is opened again
//! from its files.

use std::mem::size_of;

use crate::archive::commands;
use crate::archive::deadlines;
use crate::archive::intake;
use crate::archive::invariants;
use crate::archive::journaling;
use crate::archive::planner;
use crate::archive::requests;
use crate::archive::state::{Expect, Owner, State, WaitStats};
use crate::archive::stepper::Stepper;
use crate::base::fault::InternalFault;
use crate::base::hash::ChainHash;
use crate::base::ids::PlaceId;
use crate::base::units::{Epoch, TimeMs};
use crate::model::command::Command;
use crate::model::event::Stop;
use crate::model::fact::ForeignDigest;
use crate::model::object::CopyRecord;
use crate::model::outcome::{Answer, WorkClass};
use crate::model::places::PlaceTable;
use crate::model::record::Link;
use crate::model::settings::Settings;
use crate::model::step::Step;
use crate::model::wish::WishKind;
use crate::plan::job::Entry;
use crate::plan::queue::{IncomingSlot, Slot};

/// The memory the core reserves at most, by table, in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUse {
    /// The window, with every copy an object can have.
    pub window: u64,
    /// The queues of the person, repair and check classes.
    pub queues: u64,
    /// The queue of offered objects, with their largest foreign digests.
    pub incoming: u64,
    /// The place table and presence.
    pub places: u64,
    /// The domain tree.
    pub domains: u64,
    /// The journal's pending batch and the record in flight.
    pub journal: u64,
    /// All of them.
    pub total: u64,
}

/// One archive.
pub struct Archive<H: ChainHash> {
    settings: Settings,
    hasher: H,
    state: State,
    broken: Option<InternalFault>,
    armed: Option<&'static str>,
}

impl<H: ChainHash> Archive<H> {
    /// Opens an archive: it asks for the journals of every place, and runs once they are merged
    /// (`Command::Merge`). `epoch` must be larger than any earlier run's.
    pub fn open(settings: Settings, hasher: H, now: TimeMs, epoch: Epoch) -> (Archive<H>, Step) {
        let state = State::new(&settings, now, epoch);
        let mut archive = Archive {
            settings,
            hasher,
            state,
            broken: None,
            armed: None,
        };
        let step = archive.run(now, |st| {
            let _wish = st.wish(WishKind::ReadJournals, Owner::Read, Expect::Done);
        });
        (archive, step)
    }

    /// Takes one command and returns everything it caused.
    pub fn step(&mut self, at: TimeMs, command: &Command) -> Step {
        self.run(at, |st| commands::dispatch(st, command))
    }

    /// Runs one step: the command, then the archive's own progress, then the checks.
    fn run(&mut self, at: TimeMs, command: impl FnOnce(&mut Stepper<'_>)) -> Step {
        if let Some(fault) = self.broken {
            return Step::new(Answer::Fault(fault));
        }
        self.state.now = self.state.now.max(at);
        let mut st = Stepper {
            state: &mut self.state,
            settings: &self.settings,
            hasher: &self.hasher,
            step: Step::new(Answer::Taken),
            fault: None,
        };
        command(&mut st);
        advance(&mut st);
        st.step.next_deadline = deadlines::next(&st);
        invariants::check(&mut st);
        let armed = self.armed.take().map(|rule| InternalFault { rule });
        match st.fault.or(armed) {
            None => st.step,
            Some(fault) => {
                self.broken = Some(fault);
                Step::new(Answer::Fault(fault))
            }
        }
    }

    /// The broken rule this run met, if any.
    #[must_use]
    pub fn fault(&self) -> Option<InternalFault> {
        self.broken
    }

    /// Makes the next step end in an internal fault naming `rule`, to test that a fault gives
    /// out nothing. For tests only.
    pub fn arm_fault_for_tests(&mut self, rule: &'static str) {
        self.armed = Some(rule);
    }

    /// The declared tree and places.
    #[must_use]
    pub fn places(&self) -> &PlaceTable {
        &self.state.places
    }

    /// The writer's last committed record.
    #[must_use]
    pub fn head(&self) -> Option<Link> {
        self.state.chain.head()
    }

    /// The writer.
    #[must_use]
    pub fn writer(&self) -> PlaceId {
        self.state.chain.writer()
    }

    /// True once the journals are merged and no stop waits.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.state.is_running()
    }

    /// The stop waiting for a person, if any.
    #[must_use]
    pub fn stop(&self) -> Option<Stop> {
        self.state.stop
    }

    /// The objects in the window.
    #[must_use]
    pub fn window_len(&self) -> usize {
        self.state.window.len()
    }

    /// The objects waiting in a class's queue.
    #[must_use]
    pub fn queue_len(&self, class: WorkClass) -> usize {
        let queues = &self.state.queues;
        match class {
            WorkClass::New => queues.incoming.len(),
            WorkClass::Person => queues.person.len(),
            WorkClass::Repair => queues.repair.len(),
            WorkClass::Check => queues.check.len(),
        }
    }

    /// The wishes in flight.
    #[must_use]
    pub fn wishes_in_flight(&self) -> usize {
        self.state.flights.len()
    }

    /// The facts waiting for a record.
    #[must_use]
    pub fn pending_facts(&self) -> u64 {
        self.state.chain.pending_count()
    }

    /// The longest waits seen in the queues, counting the items still waiting at their fronts.
    #[must_use]
    pub fn waits(&self) -> WaitStats {
        let mut waits = self.state.waits;
        let queues = &self.state.queues;
        let fronts = [
            queues.incoming.front().map(|slot| (slot.since, slot.turn)),
            queues.person.front().map(|slot| (slot.since, slot.turn)),
            queues.repair.front().map(|slot| (slot.since, slot.turn)),
            queues.check.front().map(|slot| (slot.since, slot.turn)),
        ];
        let turn = self.state.scheduler.turn();
        for (index, front) in fronts.into_iter().enumerate() {
            let Some((since, queued)) = front else {
                continue;
            };
            if let Some(most) = waits.turns_max.get_mut(index) {
                *most = (*most).max(turn.saturating_sub(queued));
            }
            if let Some(most) = waits.time_max.get_mut(index) {
                *most = (*most).max(self.state.now.since(since));
            }
        }
        waits
    }

    /// The stated bound on a class's wait, in scheduler turns.
    #[must_use]
    pub fn wait_bound_turns(&self, class: WorkClass) -> u64 {
        let values = self.settings.values();
        let capacity = match class {
            WorkClass::New => values.incoming_slots_max,
            WorkClass::Person | WorkClass::Repair | WorkClass::Check => values.queue_slots_max,
        };
        self.state.scheduler.wait_bound_turns(class, capacity)
    }

    /// The most memory the core's tables take with these settings, by `size_of` of their
    /// entries times their fixed sizes. Heap bytes per entry (copies, foreign digests, facts)
    /// are counted at their limits.
    #[must_use]
    pub fn memory_budget(&self) -> MemoryUse {
        budget_of(&self.settings)
    }
}

/// Everything a step does after its command, in this order.
fn advance(st: &mut Stepper<'_>) {
    deadlines::expire(st);
    if !st.state.is_running() {
        return;
    }
    journaling::commit_if_held(st);
    planner::drive(st);
    journaling::send(st);
    journaling::ship(st);
    intake::scan(st);
    requests::scan(st);
    intake::dispatch(st);
}

/// The size of `T` as a count of bytes.
fn bytes_of<T>() -> u64 {
    u64::try_from(size_of::<T>()).unwrap_or(u64::MAX)
}

/// The memory the tables of `settings` take at most.
fn budget_of(settings: &Settings) -> MemoryUse {
    use crate::model::defaults::{
        FOREIGN_DIGESTS_MAX, FOREIGN_METHOD_BYTES_MAX, FOREIGN_VALUE_BYTES_MAX,
    };
    let values = settings.values();
    let copies = values.places_max.saturating_mul(bytes_of::<CopyRecord>());
    let foreign_one = bytes_of::<ForeignDigest>()
        .saturating_add(FOREIGN_METHOD_BYTES_MAX)
        .saturating_add(FOREIGN_VALUE_BYTES_MAX);
    let foreign = FOREIGN_DIGESTS_MAX.saturating_mul(foreign_one);
    let entry = bytes_of::<Entry>()
        .saturating_add(copies)
        .saturating_add(foreign);
    let window = values.window_entries_max.saturating_mul(entry);
    let queues = values
        .queue_slots_max
        .saturating_mul(3)
        .saturating_mul(bytes_of::<Slot>());
    let incoming_one = bytes_of::<IncomingSlot>().saturating_add(foreign);
    let incoming = values.incoming_slots_max.saturating_mul(incoming_one);
    let place_one = bytes_of::<crate::model::domain::PlaceDeclaration>()
        .saturating_add(bytes_of::<crate::archive::state::Presence>());
    let places = values.places_max.saturating_mul(place_one);
    let domains = values
        .domain_nodes_max
        .saturating_mul(bytes_of::<crate::model::domain::DomainDeclaration>());
    let journal = journal_budget(values.journal_batch_facts_max, foreign);
    let parts = [window, queues, incoming, places, domains, journal];
    let total = parts.iter().copied().fold(0_u64, u64::saturating_add);
    MemoryUse {
        window,
        queues,
        incoming,
        places,
        domains,
        journal,
        total,
    }
}

/// The journal's batch at its budget, the record in flight and its bytes.
fn journal_budget(batch: u64, foreign: u64) -> u64 {
    use crate::model::defaults::PENDING_RECORDS_MAX;
    let fact_bytes = bytes_of::<crate::model::fact::Fact>().saturating_add(foreign);
    batch
        .saturating_mul(PENDING_RECORDS_MAX.saturating_add(2))
        .saturating_mul(fact_bytes)
}
