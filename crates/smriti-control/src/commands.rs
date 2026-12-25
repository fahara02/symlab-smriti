//! A person's and a host's commands: open, extend and close a job; pause, resume and cancel a
//! job, a class or everything; add a gate. Each is recorded for the control log.

use smriti_core::TimeMs;

use crate::control::{Control, Hold, Ticket};
use crate::error::ControlError;
use crate::gate::{Gate, GateId, GateSpec};
use crate::job::{Job, JobId, JobSpec, JobState};
use crate::record::{ControlRecord, Target};

impl Control {
    /// Opens a job; the oldest closed job is forgotten when the table is full.
    ///
    /// # Errors
    /// [`ControlError::JobTableFull`] when every job held is open.
    pub fn open_job(&mut self, now: TimeMs, spec: JobSpec) -> Result<JobId, ControlError> {
        let now = self.moment(now);
        let held = u64::try_from(self.jobs.len()).unwrap_or(u64::MAX);
        if held >= self.config.jobs_max {
            let oldest_closed = self.jobs.values().find(|job| job.state.is_closed());
            let id = oldest_closed
                .map(|job| job.id)
                .ok_or(ControlError::JobTableFull)?;
            let _forgotten = self.jobs.remove(&id);
        }
        let id = JobId(self.next_job);
        self.next_job = self.next_job.saturating_add(1);
        let mut job = Job::open(id, &spec, now);
        let runs = !self.person_paused(&job);
        job.settle_clock(now, runs);
        let _replaced = self.jobs.insert(id, job);
        self.emit(ControlRecord::Open {
            job: id,
            kind: spec.kind,
            class: spec.class,
            at: now,
            open_ended: spec.items == 0,
        });
        self.checkpoint(now, id);
        Ok(id)
    }

    /// Adds items and bytes to an open job's totals.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`] or [`ControlError::JobOver`].
    pub fn extend(
        &mut self,
        now: TimeMs,
        id: JobId,
        (items, bytes): (u64, u64),
    ) -> Result<(), ControlError> {
        let now = self.moment(now);
        let job = self.open_job_mut(id)?;
        job.progress.total_items = job.progress.total_items.saturating_add(items);
        job.progress.total_bytes = job.progress.total_bytes.saturating_add(bytes);
        self.checkpoint(now, id);
        Ok(())
    }

    /// Says a job has all its tickets: its totals become what it was given, and it finishes
    /// once they end.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`] or [`ControlError::JobOver`].
    pub fn close(&mut self, now: TimeMs, id: JobId) -> Result<(), ControlError> {
        let now = self.moment(now);
        let job = self.open_job_mut(id)?;
        let given = job.progress.accounted().saturating_add(job.queued);
        job.progress.total_items = given.saturating_add(job.running);
        job.open_ended = false;
        self.checkpoint(now, id);
        self.settle_end(now, id);
        Ok(())
    }

    /// A job that is not over, to change.
    fn open_job_mut(&mut self, id: JobId) -> Result<&mut Job, ControlError> {
        let job = self.job_mut(id)?;
        if job.state.is_closed() {
            let state = job.state;
            return Err(ControlError::JobOver { job: id, state });
        }
        Ok(job)
    }

    /// Pauses a job, a class or everything: no ticket of it starts until it is resumed;
    /// running tickets finish. Pausing what is paused changes nothing and records nothing.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`] or [`ControlError::JobOver`] for a job target.
    pub fn pause(&mut self, now: TimeMs, target: Target) -> Result<(), ControlError> {
        self.set_paused(now, target, true)
    }

    /// Resumes what [`Control::pause`] paused. Resuming everything clears the global pause
    /// only; classes and jobs paused one by one stay paused.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`] or [`ControlError::JobOver`] for a job target.
    pub fn resume(&mut self, now: TimeMs, target: Target) -> Result<(), ControlError> {
        self.set_paused(now, target, false)
    }

    /// Pauses or resumes, records it when it changed something, and settles the clocks.
    fn set_paused(&mut self, now: TimeMs, target: Target, pause: bool) -> Result<(), ControlError> {
        let now = self.moment(now);
        let changed = match target {
            Target::All => std::mem::replace(&mut self.paused_all, pause) != pause,
            Target::Class(class) => {
                let before = self.paused_classes;
                self.paused_classes = if pause {
                    before.with(class)
                } else {
                    before.without(class)
                };
                before != self.paused_classes
            }
            Target::Job(id) => self.set_job_paused(id, pause)?,
        };
        if changed {
            self.retime(now);
            self.emit(if pause {
                ControlRecord::Pause(target)
            } else {
                ControlRecord::Resume(target)
            });
        }
        Ok(())
    }

    /// Pauses or resumes one job; true when its state changed.
    fn set_job_paused(&mut self, id: JobId, pause: bool) -> Result<bool, ControlError> {
        let job = self.open_job_mut(id)?;
        let wanted = if pause {
            JobState::Paused
        } else {
            JobState::Running
        };
        Ok(std::mem::replace(&mut job.state, wanted) != wanted)
    }

    /// Cancels a job: its queued tickets are dropped and handed back, so the host forgets
    /// them; no ticket of it starts again; running tickets finish and what finished is kept.
    /// The job is cancelled once none runs.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`] or [`ControlError::JobOver`].
    pub fn cancel(&mut self, now: TimeMs, id: JobId) -> Result<Vec<Ticket>, ControlError> {
        let now = self.moment(now);
        let job = self.open_job_mut(id)?;
        job.state = JobState::Cancelling;
        job.queued = 0;
        let class = job.class;
        let queue = self.queue_mut(class)?;
        let (dropped, kept): (Vec<_>, Vec<_>) =
            queue.drain(..).partition(|queued| queued.ticket.job == id);
        queue.extend(kept);
        let dropped: Vec<Ticket> = dropped.into_iter().map(|queued| queued.ticket).collect();
        for ticket in &dropped {
            let _known = self.known.remove(&(ticket.job, ticket.item));
        }
        self.emit(ControlRecord::Cancel(id));
        self.settle_end(now, id);
        Ok(dropped)
    }

    /// Cancels every job that is not over; the tickets dropped, by job.
    pub fn cancel_all(&mut self, now: TimeMs) -> Vec<Ticket> {
        let open: Vec<JobId> = self
            .jobs
            .values()
            .filter(|job| !job.state.is_closed())
            .map(|job| job.id)
            .collect();
        let dropped = open.into_iter().filter_map(|id| self.cancel(now, id).ok());
        dropped.flatten().collect()
    }

    /// Takes a host's recount of a job (from the index, after a restart): the counts never go
    /// down, so a checkpoint older than the work is brought up to it.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`].
    pub fn reconcile(
        &mut self,
        now: TimeMs,
        id: JobId,
        (done_items, done_bytes): (u64, u64),
    ) -> Result<(), ControlError> {
        let now = self.moment(now);
        let job = self.job_mut(id)?;
        let progress = &mut job.progress;
        progress.done_items = progress.done_items.max(done_items);
        progress.done_bytes = progress.done_bytes.max(done_bytes);
        progress.total_items = progress.total_items.max(progress.accounted());
        progress.total_bytes = progress.total_bytes.max(progress.done_bytes);
        self.checkpoint(now, id);
        self.settle_end(now, id);
        Ok(())
    }

    /// Adds a health gate, to be asked first at the next call.
    pub fn add_gate(&mut self, now: TimeMs, spec: GateSpec) -> GateId {
        let now = self.moment(now);
        let id = GateId(u32::try_from(self.gates.len()).unwrap_or(u32::MAX));
        self.gates.push(Gate::new(spec, now));
        id
    }

    /// The earliest moment a held ticket may be released by itself: a window opening, a
    /// gate asked again. None when only a person's command can release anything.
    pub(crate) fn release_at(&self, now: TimeMs) -> Option<TimeMs> {
        let mut soonest: Option<TimeMs> = None;
        for class in crate::class::Class::ALL {
            let Some(queue) = self.queues.get(class.index()) else {
                continue;
            };
            if queue.is_empty() {
                continue;
            }
            let at = match self.class_hold(class, now) {
                Some(Hold::PausedAll | Hold::PausedClass) => None,
                Some(Hold::Gate(_)) => self.gates.iter().map(Gate::next_probe).min(),
                Some(Hold::Window(opens)) => Some(opens),
                None => self.place_release(queue, now),
            };
            soonest = earliest(soonest, at);
        }
        soonest
    }

    /// The soonest a ticket of a queue held only by its place window may start.
    fn place_release(
        &self,
        queue: &std::collections::VecDeque<crate::control::Queued>,
        now: TimeMs,
    ) -> Option<TimeMs> {
        queue
            .iter()
            .filter_map(|queued| self.place_opens_at(&queued.ticket, now))
            .min()
    }
}

/// The earlier of two moments, either of which may be missing.
fn earliest(first: Option<TimeMs>, second: Option<TimeMs>) -> Option<TimeMs> {
    match (first, second) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one @ Some(_), None) => one,
        (None, other) => other,
    }
}
