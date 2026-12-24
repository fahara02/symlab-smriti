//! The injectable fault hook: it stops a write after any step of the recipe, as a crash of the
//! process would, or makes an fsync fail. Places call it; production uses [`NoFaults`].

use crate::error::SyncTarget;

/// The steps of the create-only write recipe, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PutStep {
    /// The temporary file exists, still empty.
    TempCreated,
    /// Every byte is written to the temporary file.
    Written,
    /// The temporary file is fsynced.
    FileSynced,
    /// The file has its final name (no-replace rename, link, or conditional create).
    Renamed,
    /// The folder holding the final name is fsynced.
    DirectorySynced,
    /// The file was read back and its hash compared.
    ReadBack,
}

impl PutStep {
    /// Every step, in order.
    pub const ALL: [PutStep; 6] = [
        PutStep::TempCreated,
        PutStep::Written,
        PutStep::FileSynced,
        PutStep::Renamed,
        PutStep::DirectorySynced,
        PutStep::ReadBack,
    ];
}

/// Decides where a write is broken. Called by the place at each point; must be cheap.
pub trait FaultHook: Send + Sync {
    /// Whether the process "crashes" right after `step`: the place returns at once, cleaning
    /// nothing up, exactly as a killed process would leave things.
    fn crash_after(&self, step: PutStep) -> bool;

    /// Whether the fsync of `target` fails, as if the system had reported an error.
    fn fsync_fails(&self, target: SyncTarget) -> bool;
}

/// No faults: the hook for real use.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFaults;

impl FaultHook for NoFaults {
    fn crash_after(&self, _step: PutStep) -> bool {
        false
    }

    fn fsync_fails(&self, _target: SyncTarget) -> bool {
        false
    }
}

/// A hook that breaks one chosen point: for tests and the contract suite.
#[derive(Clone, Copy, Debug, Default)]
pub struct FaultAt {
    /// Crash right after this step, if set.
    pub crash_after: Option<PutStep>,
    /// Fail the fsync of this target, if set.
    pub fsync_fails: Option<SyncTarget>,
}

impl FaultHook for FaultAt {
    fn crash_after(&self, step: PutStep) -> bool {
        self.crash_after == Some(step)
    }

    fn fsync_fails(&self, target: SyncTarget) -> bool {
        self.fsync_fails == Some(target)
    }
}
