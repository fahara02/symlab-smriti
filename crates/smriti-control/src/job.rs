//! Jobs: a named piece of work (an adopt, a fetch-back, a repair sweep, a sync, a check sweep)
//! made of tickets, with its progress and an ETA from the rate measured while it ran.

use smriti_core::TimeMs;

use crate::class::Class;

/// The id of a job, from 1, never used twice in one control log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JobId(pub u64);

/// What a job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobKind {
    /// Adopting a tree or picking up offered objects.
    Adopt,
    /// Bringing objects back to a person.
    FetchBack,
    /// Writing copies that are below their target.
    RepairSweep,
    /// Comparing with and moving to another engine.
    Sync,
    /// Checking copies that are due.
    CheckSweep,
}

impl JobKind {
    /// Every kind.
    pub const ALL: [JobKind; 5] = [
        JobKind::Adopt,
        JobKind::FetchBack,
        JobKind::RepairSweep,
        JobKind::Sync,
        JobKind::CheckSweep,
    ];

    /// The class a job of this kind runs in unless its spec says otherwise.
    #[must_use]
    pub const fn default_class(self) -> Class {
        match self {
            JobKind::Adopt => Class::New,
            JobKind::FetchBack => Class::Person,
            JobKind::RepairSweep => Class::Repair,
            JobKind::Sync => Class::Sync,
            JobKind::CheckSweep => Class::Check,
        }
    }

    /// The short name used in the control log.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            JobKind::Adopt => "adopt",
            JobKind::FetchBack => "fetch-back",
            JobKind::RepairSweep => "repair-sweep",
            JobKind::Sync => "sync",
            JobKind::CheckSweep => "check-sweep",
        }
    }

    /// The kind of a short name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<JobKind> {
        JobKind::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

/// Where a job stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobState {
    /// Its tickets are served.
    Running,
    /// Paused by a person: none of its tickets starts.
    Paused,
    /// Cancel was asked: no ticket starts, the running ones finish.
    Cancelling,
    /// Cancelled: what finished is kept, nothing is half done.
    Cancelled,
    /// Every item accounted for.
    Finished,
}

impl JobState {
    /// The short name used in the control log and in reports.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            JobState::Running => "running",
            JobState::Paused => "paused",
            JobState::Cancelling => "cancelling",
            JobState::Cancelled => "cancelled",
            JobState::Finished => "finished",
        }
    }

    /// True when the job takes no new tickets.
    #[must_use]
    pub const fn is_closed(self) -> bool {
        match self {
            JobState::Running | JobState::Paused => false,
            JobState::Cancelling | JobState::Cancelled | JobState::Finished => true,
        }
    }
}

/// What a host asks for when it opens a job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobSpec {
    /// What the job does.
    pub kind: JobKind,
    /// The class its tickets run in.
    pub class: Class,
    /// Items it is known to hold; more may be added. 0 opens a job that ends only when the
    /// host closes it.
    pub items: u64,
    /// Bytes it is known to move or read; more may be added.
    pub bytes: u64,
}

impl JobSpec {
    /// A spec in the kind's own class.
    #[must_use]
    pub const fn new(kind: JobKind, items: u64, bytes: u64) -> JobSpec {
        JobSpec {
            kind,
            class: kind.default_class(),
            items,
            bytes,
        }
    }
}

/// How far a job has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Items finished well.
    pub done_items: u64,
    /// Items that failed or were given up.
    pub failed_items: u64,
    /// Items in all.
    pub total_items: u64,
    /// Bytes of the items finished well.
    pub done_bytes: u64,
    /// Bytes in all.
    pub total_bytes: u64,
    /// Time the job was running (not paused), in milliseconds: the base of its rate.
    pub active_ms: u64,
}

impl Progress {
    /// Items done or failed.
    #[must_use]
    pub const fn accounted(&self) -> u64 {
        self.done_items.saturating_add(self.failed_items)
    }

    /// The bytes still to do.
    #[must_use]
    pub const fn bytes_left(&self) -> u64 {
        self.total_bytes.saturating_sub(self.done_bytes)
    }

    /// The items still to do.
    #[must_use]
    pub const fn items_left(&self) -> u64 {
        self.total_items.saturating_sub(self.accounted())
    }
}

/// When a job is expected to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eta {
    /// Nothing measured yet.
    Unknown,
    /// The job is paused or held; the clock of its rate stands still.
    Stopped,
    /// The job is over.
    Over,
    /// In about this many milliseconds at the rate measured so far.
    In(u64),
}

/// The ETA of a progress: the work left at the rate measured over the active time, by bytes
/// when the job counts bytes, otherwise by items. Rounded up.
#[must_use]
pub fn eta_of(progress: &Progress) -> Eta {
    let (left, done) = if progress.total_bytes > 0 {
        (progress.bytes_left(), progress.done_bytes)
    } else {
        (progress.items_left(), progress.accounted())
    };
    if left == 0 {
        return Eta::In(0);
    }
    if done == 0 || progress.active_ms == 0 {
        return Eta::Unknown;
    }
    let product = u128::from(left).saturating_mul(u128::from(progress.active_ms));
    let ms = product.div_ceil(u128::from(done));
    Eta::In(u64::try_from(ms).unwrap_or(u64::MAX))
}

/// A job as the controller holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// Its id.
    pub id: JobId,
    /// What it does.
    pub kind: JobKind,
    /// The class of its tickets.
    pub class: Class,
    /// Where it stands.
    pub state: JobState,
    /// How far it has come.
    pub progress: Progress,
    /// Tickets queued.
    pub queued: u64,
    /// Tickets running.
    pub running: u64,
    /// When it opened.
    pub opened: TimeMs,
    /// Since when its active time runs, while it runs.
    pub active_since: Option<TimeMs>,
    /// Items accounted for at the last checkpoint written.
    pub checkpoint_at: u64,
    /// True for a job opened without a count of items: it ends only when the host closes it.
    pub open_ended: bool,
}

impl Job {
    /// A job opened at `now` from its spec.
    #[must_use]
    pub fn open(id: JobId, spec: &JobSpec, now: TimeMs) -> Job {
        Job {
            id,
            kind: spec.kind,
            class: spec.class,
            state: JobState::Running,
            progress: Progress {
                total_items: spec.items,
                total_bytes: spec.bytes,
                ..Progress::default()
            },
            queued: 0,
            running: 0,
            opened: now,
            active_since: Some(now),
            checkpoint_at: 0,
            open_ended: spec.items == 0,
        }
    }

    /// Adds the time since the active clock last ran to the active time, and restarts it at
    /// `now` when `keep_running`.
    pub fn settle_clock(&mut self, now: TimeMs, keep_running: bool) {
        if let Some(since) = self.active_since {
            let ran = now.since(since).0;
            self.progress.active_ms = self.progress.active_ms.saturating_add(ran);
        }
        self.active_since = if keep_running { Some(now) } else { None };
    }

    /// The progress with the active time brought up to `now`.
    #[must_use]
    pub fn progress_at(&self, now: TimeMs) -> Progress {
        let mut progress = self.progress;
        if let Some(since) = self.active_since {
            progress.active_ms = progress.active_ms.saturating_add(now.since(since).0);
        }
        progress
    }

    /// The ETA at `now`.
    #[must_use]
    pub fn eta(&self, now: TimeMs, held: bool) -> Eta {
        if self.state.is_closed() {
            return Eta::Over;
        }
        if held || self.state == JobState::Paused {
            return Eta::Stopped;
        }
        eta_of(&self.progress_at(now))
    }

    /// True when every item is accounted for and nothing is queued or running.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        !self.open_ended && self.queued == 0 && self.running == 0 && self.progress.items_left() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::{Eta, Progress, eta_of};

    // covers: REQ-CONTROL-001
    #[test]
    fn the_eta_follows_the_measured_rate() {
        let mut progress = Progress {
            total_bytes: 1_000,
            ..Progress::default()
        };
        assert_eq!(eta_of(&progress), Eta::Unknown);
        progress.done_bytes = 250;
        progress.active_ms = 1_000;
        assert_eq!(eta_of(&progress), Eta::In(3_000));
        progress.done_bytes = 1_000;
        assert_eq!(eta_of(&progress), Eta::In(0));
        let by_items = Progress {
            total_items: 10,
            done_items: 3,
            failed_items: 1,
            active_ms: 400,
            ..Progress::default()
        };
        assert_eq!(eta_of(&by_items), Eta::In(600));
    }
}
