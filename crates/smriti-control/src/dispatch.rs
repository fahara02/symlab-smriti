//! Tickets in and out: submit, the choice of the next ticket to start, and its end.

use smriti_core::TimeMs;

use crate::class::Class;
use crate::control::{Control, Next, Outcome, Queued, Ticket};
use crate::error::ControlError;
use crate::job::JobState;
use crate::record::ControlRecord;
use crate::window::Scope;

impl Control {
    /// Queues a ticket of an open job. A job's totals grow when its tickets pass them.
    ///
    /// # Errors
    /// [`ControlError::UnknownJob`], [`ControlError::JobOver`], [`ControlError::TicketTooLarge`],
    /// [`ControlError::DuplicateTicket`] or [`ControlError::QueueFull`]; nothing changed.
    pub fn submit(&mut self, now: TimeMs, ticket: Ticket) -> Result<(), ControlError> {
        let now = self.moment(now);
        let max = self.config.ticket_bytes_max;
        if ticket.bytes > max {
            let bytes = ticket.bytes;
            return Err(ControlError::TicketTooLarge { bytes, max });
        }
        let job = self
            .jobs
            .get(&ticket.job)
            .ok_or(ControlError::UnknownJob(ticket.job))?;
        if job.state.is_closed() {
            let (job, state) = (job.id, job.state);
            return Err(ControlError::JobOver { job, state });
        }
        if self.known.contains(&(ticket.job, ticket.item)) {
            return Err(ControlError::DuplicateTicket);
        }
        let class = job.class;
        let queue = self.queue_mut(class)?;
        if u64::try_from(queue.len()).unwrap_or(u64::MAX) >= self.config.queue_slots {
            return Err(ControlError::QueueFull(class));
        }
        let turn = self.rota.turns();
        self.queue_mut(class)?.push_back(Queued {
            ticket,
            since: now,
            turn,
        });
        let _fresh = self.known.insert((ticket.job, ticket.item));
        let job = self.job_mut(ticket.job)?;
        job.queued = job.queued.saturating_add(1);
        grow_totals(job, ticket.bytes);
        Ok(())
    }

    /// The queue of a class.
    pub(crate) fn queue_mut(
        &mut self,
        class: Class,
    ) -> Result<&mut std::collections::VecDeque<Queued>, ControlError> {
        self.queues
            .get_mut(class.index())
            .ok_or(ControlError::QueueFull(class))
    }

    /// The ticket to start now, if any; see [`Next`]. Asks the gates that are due first. A
    /// ticket returned is running from now on.
    pub fn next(&mut self, now: TimeMs) -> Next {
        let now = self.moment(now);
        for gate in &mut self.gates {
            gate.poll(now);
        }
        if self.queues.iter().all(std::collections::VecDeque::is_empty) {
            return Next::Idle;
        }
        let ready = |class: Class| self.first_ready(class, now).is_some();
        let Some((slot, class)) = self.rota.peek(&ready) else {
            return Next::Wait {
                until: self.release_at(now),
            };
        };
        let Some(position) = self.first_ready(class, now) else {
            return Next::Wait { until: None };
        };
        let Some(queued) = self.queues.get(class.index()).and_then(|q| q.get(position)) else {
            return Next::Wait { until: None };
        };
        let ticket = queued.ticket;
        let cap_ready = self.cap_ready_at(&ticket, now);
        if cap_ready > now {
            return Next::Wait {
                until: Some(cap_ready),
            };
        }
        self.start((slot, class), position, now)
    }

    /// The position of the first ticket of a class that may start at `now`, if the class is
    /// not held.
    fn first_ready(&self, class: Class, now: TimeMs) -> Option<usize> {
        if self.class_hold(class, now).is_some() {
            return None;
        }
        let queue = self.queues.get(class.index())?;
        queue
            .iter()
            .position(|queued| self.ticket_ready(&queued.ticket, now))
    }

    /// True when the ticket's job runs and its place's window is open.
    fn ticket_ready(&self, ticket: &Ticket, now: TimeMs) -> bool {
        let job_runs = self
            .jobs
            .get(&ticket.job)
            .is_some_and(|job| job.state == JobState::Running);
        job_runs && self.place_opens_at(ticket, now).is_none()
    }

    /// When the ticket's place window is closed, the moment it opens.
    pub(crate) fn place_opens_at(&self, ticket: &Ticket, now: TimeMs) -> Option<TimeMs> {
        let rule = self.config.rule(Scope::Place(ticket.place?))?;
        rule.opens_at(now, self.config.offset)
    }

    /// The moment the caps let the ticket start.
    fn cap_ready_at(&mut self, ticket: &Ticket, now: TimeMs) -> TimeMs {
        let mut ready = now;
        let place = ticket
            .place
            .and_then(|place| self.place_buckets.get_mut(&place));
        for bucket in self.bucket.iter_mut().chain(place) {
            bucket.refill(now);
            ready = ready.max(bucket.ready_at(ticket.bytes, now));
        }
        ready
    }

    /// Starts the ticket at `position` of the class's queue, taking the turn at `slot`.
    fn start(&mut self, (slot, class): (usize, Class), position: usize, now: TimeMs) -> Next {
        let Some(queued) = self
            .queues
            .get_mut(class.index())
            .and_then(|q| q.remove(position))
        else {
            return Next::Wait { until: None };
        };
        let ticket = queued.ticket;
        self.note_wait(class, &queued, now);
        self.rota.take(slot);
        let place = ticket
            .place
            .and_then(|place| self.place_buckets.get_mut(&place));
        for bucket in self.bucket.iter_mut().chain(place) {
            bucket.take(ticket.bytes);
        }
        let _replaced = self.running.insert((ticket.job, ticket.item), ticket);
        if let Some(job) = self.jobs.get_mut(&ticket.job) {
            job.queued = job.queued.saturating_sub(1);
            job.running = job.running.saturating_add(1);
        }
        Next::Run(ticket)
    }

    /// Keeps the longest wait of the class.
    fn note_wait(&mut self, class: Class, queued: &Queued, now: TimeMs) {
        let turns = self.rota.turns().saturating_sub(queued.turn);
        let waited = now.since(queued.since).0;
        if let Some(most) = self.waited_turns.get_mut(class.index()) {
            *most = (*most).max(turns);
        }
        if let Some(most) = self.waited_ms.get_mut(class.index()) {
            *most = (*most).max(waited);
        }
    }

    /// Records the end of a running ticket. What finished is kept whatever the job's state.
    ///
    /// # Errors
    /// [`ControlError::NotRunning`] when no such ticket runs; nothing changed.
    pub fn finished(
        &mut self,
        now: TimeMs,
        ticket: Ticket,
        outcome: Outcome,
    ) -> Result<(), ControlError> {
        let now = self.moment(now);
        let key = (ticket.job, ticket.item);
        let started = self.running.remove(&key).ok_or(ControlError::NotRunning)?;
        let _known = self.known.remove(&key);
        let every = self.config.checkpoint_items;
        let job = self.job_mut(started.job)?;
        job.running = job.running.saturating_sub(1);
        match outcome {
            Outcome::Done => {
                job.progress.done_items = job.progress.done_items.saturating_add(1);
                job.progress.done_bytes = job.progress.done_bytes.saturating_add(started.bytes);
            }
            Outcome::Failed => {
                job.progress.failed_items = job.progress.failed_items.saturating_add(1);
            }
        }
        let due = job.progress.accounted().saturating_sub(job.checkpoint_at) >= every;
        if due {
            self.checkpoint(now, started.job);
        }
        self.settle_end(now, started.job);
        Ok(())
    }

    /// Writes a progress record for the job.
    pub(crate) fn checkpoint(&mut self, now: TimeMs, id: crate::job::JobId) {
        let Some(job) = self.jobs.get_mut(&id) else {
            return;
        };
        job.checkpoint_at = job.progress.accounted();
        let progress = job.progress_at(now);
        self.emit(ControlRecord::Progress { job: id, progress });
    }

    /// Ends the job when nothing of it is left: a cancel completes, or the job finishes.
    pub(crate) fn settle_end(&mut self, now: TimeMs, id: crate::job::JobId) {
        let Some(job) = self.jobs.get(&id) else {
            return;
        };
        let end = match job.state {
            JobState::Cancelling if job.running == 0 => JobState::Cancelled,
            JobState::Running | JobState::Paused if job.is_complete() => JobState::Finished,
            JobState::Running
            | JobState::Paused
            | JobState::Cancelling
            | JobState::Cancelled
            | JobState::Finished => return,
        };
        self.checkpoint(now, id);
        if let Some(job) = self.jobs.get_mut(&id) {
            job.settle_clock(now, false);
            job.state = end;
        }
        self.emit(match end {
            JobState::Cancelled => ControlRecord::Cancelled(id),
            JobState::Running | JobState::Paused | JobState::Cancelling | JobState::Finished => {
                ControlRecord::Finished(id)
            }
        });
    }
}

/// Raises a job's totals so that they cover every ticket it was given.
fn grow_totals(job: &mut crate::job::Job, bytes: u64) {
    let given = job
        .progress
        .accounted()
        .saturating_add(job.queued)
        .saturating_add(job.running);
    if given > job.progress.total_items {
        job.progress.total_items = given;
        job.progress.total_bytes = job.progress.total_bytes.saturating_add(bytes);
    }
}
