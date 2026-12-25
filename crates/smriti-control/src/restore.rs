//! Opening again after a stop: the controller is rebuilt from its log alone (the files are
//! enough). Jobs come back as they were recorded, with the progress of their last checkpoint,
//! which the host may raise from its index with [`Control::reconcile`]. Nothing runs after a
//! restart, so a job being cancelled is cancelled. Queued tickets are not kept: the host gives
//! them again, as the core gives its wishes again when it opens.

use smriti_core::TimeMs;

use crate::config::ControlConfig;
use crate::control::Control;
use crate::error::{ControlError, LogProblem};
use crate::job::{Job, JobId, JobSpec, JobState};
use crate::record::{ControlRecord, Numbered, Target};

impl Control {
    /// A controller rebuilt at `now` from the records of its log, in order.
    ///
    /// # Errors
    /// [`ControlError::Config`], or [`ControlError::Log`] for records that do not follow on.
    pub fn restore(
        config: ControlConfig,
        now: TimeMs,
        records: &[Numbered],
    ) -> Result<Control, ControlError> {
        let mut control = Control::new(config, now)?;
        for numbered in records {
            control.replay(numbered).map_err(ControlError::Log)?;
        }
        control.reopen(now);
        Ok(control)
    }

    /// Applies one record of the log.
    fn replay(&mut self, numbered: &Numbered) -> Result<(), LogProblem> {
        let expected = self.seq.saturating_add(1);
        if numbered.seq != expected {
            let found = numbered.seq;
            return Err(LogProblem::Gap { expected, found });
        }
        self.seq = numbered.seq;
        match numbered.record.clone() {
            ControlRecord::Open {
                job,
                kind,
                class,
                at,
                open_ended,
            } => self.replay_open(
                job,
                JobSpec {
                    kind,
                    class,
                    items: 0,
                    bytes: 0,
                },
                (at, open_ended),
            ),
            ControlRecord::Progress { job, progress } => {
                let held = self.replayed(job)?;
                held.progress = progress;
                held.checkpoint_at = progress.accounted();
                Ok(())
            }
            ControlRecord::Pause(target) => self.replay_pause(target, true),
            ControlRecord::Resume(target) => self.replay_pause(target, false),
            ControlRecord::Cancel(job) => self.replay_state(job, JobState::Cancelling),
            ControlRecord::Cancelled(job) => self.replay_state(job, JobState::Cancelled),
            ControlRecord::Finished(job) => self.replay_state(job, JobState::Finished),
            ControlRecord::Set { at, key, value, .. } => self
                .apply_setting(at, key, value)
                .map_err(LogProblem::Setting),
        }
    }

    /// A job named by a record.
    fn replayed(&mut self, job: JobId) -> Result<&mut Job, LogProblem> {
        self.jobs.get_mut(&job).ok_or(LogProblem::UnknownJob(job))
    }

    /// A job opened.
    fn replay_open(
        &mut self,
        id: JobId,
        spec: JobSpec,
        (at, open_ended): (TimeMs, bool),
    ) -> Result<(), LogProblem> {
        if self.jobs.contains_key(&id) {
            return Err(LogProblem::Reopened(id));
        }
        let mut job = Job::open(id, &spec, at);
        job.open_ended = open_ended;
        job.active_since = None;
        let _new = self.jobs.insert(id, job);
        self.next_job = self.next_job.max(id.0.saturating_add(1));
        Ok(())
    }

    /// A job's state set.
    fn replay_state(&mut self, job: JobId, state: JobState) -> Result<(), LogProblem> {
        self.replayed(job)?.state = state;
        Ok(())
    }

    /// A pause or a resume.
    fn replay_pause(&mut self, target: Target, pause: bool) -> Result<(), LogProblem> {
        match target {
            Target::All => self.paused_all = pause,
            Target::Class(class) => {
                self.paused_classes = if pause {
                    self.paused_classes.with(class)
                } else {
                    self.paused_classes.without(class)
                };
            }
            Target::Job(id) => {
                let job = self.replayed(id)?;
                if !job.state.is_closed() {
                    job.state = if pause {
                        JobState::Paused
                    } else {
                        JobState::Running
                    };
                }
            }
        }
        Ok(())
    }

    /// After the last record: jobs being cancelled are cancelled, complete jobs finish, the
    /// clocks of running jobs start again, and the table is cut to its size.
    fn reopen(&mut self, now: TimeMs) {
        let ids: Vec<JobId> = self.jobs.keys().copied().collect();
        for id in ids {
            self.settle_end(now, id);
        }
        self.retime(now);
        self.trim();
    }

    /// Forgets the oldest closed jobs while the table holds more than its size.
    fn trim(&mut self) {
        let max = usize::try_from(self.config.jobs_max).unwrap_or(usize::MAX);
        while self.jobs.len() > max {
            let oldest = self.jobs.values().find(|job| job.state.is_closed());
            let Some(id) = oldest.map(|job| job.id) else {
                return;
            };
            let _forgotten = self.jobs.remove(&id);
        }
    }
}
