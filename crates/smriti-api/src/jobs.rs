//! Jobs: long work done in the background in the order queued, with per-item results, kept in
//! a file so that a restart takes up again what was queued or running.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::lines_file::{read_whole, write_whole};

/// Finished jobs kept.
const FINISHED_KEPT: usize = 1_000;
/// Items kept per job; older ones of an adopt are dropped from the front.
pub const ITEMS_KEPT: usize = 10_000;

/// What a job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Copy objects back to destinations.
    Fetch,
    /// Adopt a tree.
    Adopt,
}

/// Where a job is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting its turn.
    Queued,
    /// Being done.
    Running,
    /// Every item done.
    Done,
    /// Some items done, some refused or failed.
    PartlyFailed,
    /// No item done.
    Failed,
    /// Stopped by a person.
    Cancelled,
}

impl JobState {
    /// True once the job will never run again.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            JobState::Done | JobState::PartlyFailed | JobState::Failed | JobState::Cancelled
        )
    }
}

/// One item of a job.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// The object, when known.
    pub object: Option<String>,
    /// The destination (fetch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<String>,
    /// The file (adopt).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// `pending`, or the item's result.
    pub result: String,
    /// The reason code, or none.
    pub reason: Option<String>,
    /// Tries so far.
    pub attempts: u32,
}

/// How far a job is.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Items finished.
    pub done: u64,
    /// Items in all, when known.
    pub total: Option<u64>,
    /// Bytes finished.
    pub bytes_done: u64,
    /// Bytes in all, when known.
    pub bytes_total: Option<u64>,
    /// Bytes per second over the running time so far.
    pub rate_bps: Option<u64>,
    /// Time left, when known.
    pub eta_ms: Option<u64>,
}

/// Items by result.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// Sent (fetch) or accepted (adopt).
    pub sent: u64,
    /// Refused: final at once.
    pub refused: u64,
    /// Failed after the last try.
    pub failed: u64,
}

/// What an adopt job reads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptSpec {
    /// The tree.
    pub root: String,
    /// The suffix of a manifest's name.
    pub manifest_suffix: String,
    /// The sender's hash method.
    pub foreign_digest_method: String,
    /// Labels for every file.
    pub labels: Value,
}

/// A copy a job asked the archive to check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyCheck {
    /// The object.
    pub object: String,
    /// The place of the copy.
    pub place: String,
    /// True when the archive took the request.
    pub asked: bool,
    /// Why it could not be asked, when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// One job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// Its number.
    pub job: u64,
    /// What it does.
    pub kind: JobKind,
    /// Where it is.
    pub state: JobState,
    /// Its priority class.
    pub priority: String,
    /// When it was queued.
    pub created_ms: u64,
    /// When it last started.
    pub started_ms: Option<u64>,
    /// When it ended.
    pub finished_ms: Option<u64>,
    /// True when a restart took it up again.
    pub resumed_after_restart: bool,
    /// How far it is.
    pub progress: Progress,
    /// Items by result.
    pub counts: Counts,
    /// The items.
    pub items: Vec<Item>,
    /// The adopt's tree, for an adopt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adopt: Option<AdoptSpec>,
    /// The key of the command that queued it.
    pub idempotency_key: Option<String>,
    /// Who queued it.
    pub person: Option<String>,
    /// A cancel was asked while it ran.
    #[serde(default)]
    pub cancelling: bool,
    /// Copies the job could not read or found not hashing to their name, each asked to be
    /// checked by the archive once the job's files were delivered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<CopyCheck>,
}

impl Job {
    /// The job as answered.
    pub fn to_json(&self) -> Value {
        let mut value = serde_json::to_value(self).unwrap_or_else(|_| json!({}));
        if let Some(fields) = value.as_object_mut() {
            let _hidden = fields.remove("cancelling");
            let _hidden = fields.remove("adopt");
        }
        value
    }

    /// Back to the queue after a restart: every item pending again.
    fn take_up_again(&mut self) {
        self.state = JobState::Queued;
        self.resumed_after_restart = true;
        self.counts = Counts::default();
        self.progress = Progress {
            total: self.progress.total,
            bytes_total: self.progress.bytes_total,
            ..Progress::default()
        };
        if self.kind == JobKind::Adopt {
            self.items.clear();
        }
        for item in &mut self.items {
            item.result = "pending".to_owned();
            item.reason = None;
            item.attempts = 0;
        }
    }
}

/// Every job kept.
#[derive(Debug)]
pub struct JobTable {
    jobs: BTreeMap<u64, Job>,
    next: u64,
    path: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    next: u64,
    jobs: Vec<Job>,
}

impl JobTable {
    /// Reads the jobs kept at `path`; jobs that were queued or running are queued again.
    pub fn open(path: &Path) -> io::Result<JobTable> {
        let saved = match read_whole(path)? {
            Some(text) => serde_json::from_str::<Saved>(&text)?,
            None => Saved {
                next: 1,
                jobs: Vec::new(),
            },
        };
        let mut jobs = BTreeMap::new();
        for mut job in saved.jobs {
            if !job.state.is_final() {
                job.take_up_again();
            }
            let _earlier = jobs.insert(job.job, job);
        }
        Ok(JobTable {
            jobs,
            next: saved.next.max(1),
            path: path.to_path_buf(),
        })
    }

    /// Queues a job, giving it the next number.
    pub fn queue(&mut self, mut job: Job) -> io::Result<Job> {
        job.job = self.next;
        self.next = self.next.saturating_add(1);
        let _earlier = self.jobs.insert(job.job, job.clone());
        self.save()?;
        Ok(job)
    }

    /// The job numbered `job`.
    pub fn get(&self, job: u64) -> Option<&Job> {
        self.jobs.get(&job)
    }

    /// The job numbered `job`, to change.
    pub fn get_mut(&mut self, job: u64) -> Option<&mut Job> {
        self.jobs.get_mut(&job)
    }

    /// The lowest-numbered job that is queued.
    pub fn next_queued(&self) -> Option<u64> {
        self.jobs
            .values()
            .find(|job| job.state == JobState::Queued)
            .map(|job| job.job)
    }

    /// Jobs after `after`, ascending, at most `limit`.
    pub fn list(&self, after: u64, limit: usize) -> Vec<&Job> {
        let start = after.saturating_add(1);
        self.jobs
            .range(start..)
            .map(|(_, job)| job)
            .take(limit)
            .collect()
    }

    /// Queued and running jobs.
    pub fn waiting(&self) -> (u64, u64) {
        let count = |state| {
            let found = self.jobs.values().filter(|job| job.state == state).count();
            u64::try_from(found).unwrap_or(u64::MAX)
        };
        (count(JobState::Queued), count(JobState::Running))
    }

    /// Writes the table, keeping the last finished jobs only.
    pub fn save(&mut self) -> io::Result<()> {
        let finished: Vec<u64> = self
            .jobs
            .values()
            .filter(|job| job.state.is_final())
            .map(|job| job.job)
            .collect();
        let excess = finished.len().saturating_sub(FINISHED_KEPT);
        for job in finished.into_iter().take(excess) {
            let _gone = self.jobs.remove(&job);
        }
        let saved = Saved {
            next: self.next,
            jobs: self.jobs.values().cloned().collect(),
        };
        write_whole(&self.path, &serde_json::to_string(&saved)?)
    }
}
