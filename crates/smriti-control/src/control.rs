//! The controller: jobs and their tickets, the queues of every class, the turn order, the caps,
//! the windows and the gates. Pure: every call brings the engine's moment, nothing reads a
//! clock, and the same calls give the same answers. Decisions to keep are handed out as
//! numbered records for the control log ([`Control::take_records`]).
//!
//! A ticket is one piece of work the host will do: in the engine, one wish. The host submits
//! the tickets of a job, asks [`Control::next`] which one to start, starts it, and reports its
//! end with [`Control::finished`]. A ticket started is never stopped by the controller: pause
//! and cancel only keep tickets from starting, so nothing is left half done (guarantee 9).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use smriti_core::{PlaceId, TimeMs};

use crate::alerts::Alerts;
use crate::bucket::Bucket;
use crate::class::{Class, ClassSet};
use crate::config::ControlConfig;
use crate::error::ControlError;
use crate::gate::{Gate, GateId, GateReason, GateView};
use crate::job::{Eta, Job, JobId, JobKind, JobState, Progress};
use crate::record::{ControlRecord, Numbered};
use crate::rota::Rota;

/// One piece of work of a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticket {
    /// The job.
    pub job: JobId,
    /// The host's handle for the work, unique within the job.
    pub item: u64,
    /// The bytes it moves or reads; 0 for work that moves none.
    pub bytes: u64,
    /// The place it works at, for the place's cap and window.
    pub place: Option<PlaceId>,
}

/// How a ticket ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Done; its bytes count.
    Done,
    /// Failed or given up; its bytes do not count.
    Failed,
}

/// What the host should do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Start this ticket now.
    Run(Ticket),
    /// Tickets are queued but none may start: ask again at `until`, or after a command when
    /// `until` is none (everything queued is paused by a person).
    Wait {
        /// The earliest moment something may change by itself.
        until: Option<TimeMs>,
    },
    /// Nothing is queued.
    Idle,
}

/// Why a class or a ticket is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hold {
    /// Everything is paused by a person.
    PausedAll,
    /// The class is paused by a person.
    PausedClass,
    /// A failing gate holds it.
    Gate(GateReason),
    /// Its window is closed until this moment.
    Window(TimeMs),
}

/// The wait bound of a class (guarantee 8), as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassBound {
    /// The class.
    pub class: Class,
    /// Its turns in one cycle.
    pub share: u64,
    /// Its queue slots.
    pub slots: u64,
    /// The most turns a ticket waits while the class is not held.
    pub turns: u64,
    /// With a cap, the most a turn waits for it; none without a cap.
    pub cap_ms_per_turn: Option<u64>,
    /// With a cap and work that takes no time, the most a ticket waits: `turns` times the
    /// turn's wait plus one millisecond per turn for the engine's moments.
    pub bound_ms: Option<u64>,
    /// Why the class is held now, if it is; time held does not count against the bound.
    pub held: Option<Hold>,
    /// The most turns a ticket of the class waited so far.
    pub waited_turns_max: u64,
    /// The longest a ticket of the class waited so far, in milliseconds.
    pub waited_ms_max: u64,
}

/// A job as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobView {
    /// Its id.
    pub id: JobId,
    /// What it does.
    pub kind: JobKind,
    /// Its class.
    pub class: Class,
    /// Where it stands.
    pub state: JobState,
    /// How far it has come.
    pub progress: Progress,
    /// Tickets queued.
    pub queued: u64,
    /// Tickets running.
    pub running: u64,
    /// When it is expected to end.
    pub eta: Eta,
}

/// A queued ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Queued {
    pub ticket: Ticket,
    pub since: TimeMs,
    pub turn: u64,
}

/// The controller.
pub struct Control {
    pub(crate) config: ControlConfig,
    pub(crate) rota: Rota,
    pub(crate) queues: [VecDeque<Queued>; 5],
    pub(crate) known: BTreeSet<(JobId, u64)>,
    pub(crate) running: BTreeMap<(JobId, u64), Ticket>,
    pub(crate) jobs: BTreeMap<JobId, Job>,
    pub(crate) next_job: u64,
    pub(crate) paused_all: bool,
    pub(crate) paused_classes: ClassSet,
    pub(crate) bucket: Option<Bucket>,
    pub(crate) place_buckets: BTreeMap<PlaceId, Bucket>,
    pub(crate) gates: Vec<Gate>,
    pub(crate) records: Vec<Numbered>,
    pub(crate) seq: u64,
    pub(crate) waited_turns: [u64; 5],
    pub(crate) waited_ms: [u64; 5],
    pub(crate) now: TimeMs,
    pub(crate) alerts: Alerts,
}

impl Control {
    /// A controller with no job, its buckets full at `now`.
    ///
    /// # Errors
    /// [`ControlError::Config`] for a setting that does not fit.
    pub fn new(config: ControlConfig, now: TimeMs) -> Result<Control, ControlError> {
        config.check().map_err(ControlError::Config)?;
        let place_buckets = config
            .place_caps
            .iter()
            .map(|(place, cap)| (*place, Bucket::new(*cap, now)))
            .collect();
        Ok(Control {
            rota: Rota::new(config.shares),
            queues: Default::default(),
            known: BTreeSet::new(),
            running: BTreeMap::new(),
            jobs: BTreeMap::new(),
            next_job: 1,
            paused_all: false,
            paused_classes: ClassSet::NONE,
            bucket: config.cap.map(|cap| Bucket::new(cap, now)),
            place_buckets,
            gates: Vec::new(),
            records: Vec::new(),
            seq: 0,
            waited_turns: [0; 5],
            waited_ms: [0; 5],
            now,
            alerts: Alerts::new(config.alerts.keys_max),
            config,
        })
    }

    /// The moment of a call: never earlier than the last.
    pub(crate) fn moment(&mut self, now: TimeMs) -> TimeMs {
        self.now = self.now.max(now);
        self.now
    }

    /// Numbers a record and keeps it for the log.
    pub(crate) fn emit(&mut self, record: ControlRecord) {
        self.seq = self.seq.saturating_add(1);
        self.records.push(Numbered {
            seq: self.seq,
            record,
        });
    }

    /// The records made since the last call, to append to the control log in order.
    pub fn take_records(&mut self) -> Vec<Numbered> {
        std::mem::take(&mut self.records)
    }

    /// The number of the last record made.
    #[must_use]
    pub fn last_seq(&self) -> u64 {
        self.seq
    }

    /// A job to change.
    pub(crate) fn job_mut(&mut self, job: JobId) -> Result<&mut Job, ControlError> {
        self.jobs.get_mut(&job).ok_or(ControlError::UnknownJob(job))
    }

    /// True when a person's pause stops the job's clock.
    pub(crate) fn person_paused(&self, job: &Job) -> bool {
        self.paused_all || self.paused_classes.contains(job.class) || job.state != JobState::Running
    }

    /// Settles every job's active clock at `now` after a pause or a resume.
    pub(crate) fn retime(&mut self, now: TimeMs) {
        let ids: Vec<JobId> = self.jobs.keys().copied().collect();
        for id in ids {
            let runs = self
                .jobs
                .get(&id)
                .is_some_and(|job| !self.person_paused(job));
            if let Some(job) = self.jobs.get_mut(&id) {
                job.settle_clock(now, runs);
            }
        }
    }

    /// Why a class is held at `now`, if it is: a person's pause first, then a gate, then its
    /// window.
    #[must_use]
    pub fn class_hold(&self, class: Class, now: TimeMs) -> Option<Hold> {
        if self.paused_all {
            return Some(Hold::PausedAll);
        }
        if self.paused_classes.contains(class) {
            return Some(Hold::PausedClass);
        }
        if let Some(reason) = self.gates.iter().find_map(|gate| gate.holds(class)) {
            return Some(Hold::Gate(reason));
        }
        let rule = self.config.rule(crate::window::Scope::Class(class))?;
        rule.opens_at(now, self.config.offset).map(Hold::Window)
    }

    /// The view of a job at the last moment seen.
    #[must_use]
    pub fn job(&self, job: JobId) -> Option<JobView> {
        self.jobs.get(&job).map(|held| self.view(held))
    }

    /// Every job held, by id.
    #[must_use]
    pub fn jobs(&self) -> Vec<JobView> {
        self.jobs.values().map(|job| self.view(job)).collect()
    }

    /// The view of a job.
    fn view(&self, job: &Job) -> JobView {
        let held = self.class_hold(job.class, self.now).is_some();
        JobView {
            id: job.id,
            kind: job.kind,
            class: job.class,
            state: job.state,
            progress: job.progress_at(self.now),
            queued: job.queued,
            running: job.running,
            eta: job.eta(self.now, held),
        }
    }

    /// The wait bound of every class, highest priority first.
    #[must_use]
    pub fn bounds(&self) -> Vec<ClassBound> {
        Class::ALL
            .into_iter()
            .map(|class| self.bound(class))
            .collect()
    }

    /// The wait bound of a class.
    #[must_use]
    pub fn bound(&self, class: Class) -> ClassBound {
        let slots = self.config.queue_slots;
        let turns = self.rota.wait_bound_turns(class, slots);
        let per_turn = self.cap_wait_per_turn();
        let bound_ms = per_turn.map(|wait| {
            turns
                .saturating_mul(wait.saturating_add(1))
                .saturating_add(1)
        });
        let at = class.index();
        ClassBound {
            class,
            share: self.rota.share(class),
            slots,
            turns,
            cap_ms_per_turn: per_turn,
            bound_ms,
            held: self.class_hold(class, self.now),
            waited_turns_max: self.waited_turns.get(at).copied().unwrap_or(0),
            waited_ms_max: self.waited_ms.get(at).copied().unwrap_or(0),
        }
    }

    /// The most a turn waits for the caps: the slowest of the global and place caps.
    fn cap_wait_per_turn(&self) -> Option<u64> {
        let max = self.config.ticket_bytes_max;
        let waits = self.bucket.iter().chain(self.place_buckets.values());
        waits.map(|bucket| bucket.turn_wait_bound_ms(max)).max()
    }

    /// Every gate, in the order added.
    #[must_use]
    pub fn gates(&self) -> Vec<GateView> {
        (0_u32..)
            .zip(&self.gates)
            .map(|(id, gate)| gate.view(GateId(id)))
            .collect()
    }

    /// True when everything is paused by a person.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused_all
    }

    /// The classes paused by a person.
    #[must_use]
    pub fn paused_classes(&self) -> ClassSet {
        self.paused_classes
    }

    /// The tickets running.
    #[must_use]
    pub fn running(&self) -> Vec<Ticket> {
        self.running.values().copied().collect()
    }
}
