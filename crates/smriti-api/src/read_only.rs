//! Read-only mode: a standing mode (from the configuration, or turned on and off by a person)
//! in which reads are served and every command that would change the archive, its places or
//! the host's folders is refused with `409 read_only`. The worker's own work (checks, repairs,
//! jobs) does not run, so nothing is written to any place. Unlike a pause, it is meant to stay.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ApiError, Code};
use crate::reads::parse;
use crate::worker::{Command, Governed, Meta, VolumeCommand, Worker};

#[derive(Deserialize)]
struct ReadOnlyBody {
    on: bool,
    person: String,
    reason: String,
}

impl Command {
    /// True for a command that would change something; false for reads and for turning
    /// read-only mode itself on or off.
    pub(crate) const fn changes(&self) -> bool {
        match self {
            Command::Status
            | Command::Places
            | Command::Objects { .. }
            | Command::Query(_)
            | Command::ConfigGet
            | Command::Conflicts
            | Command::ConflictPreview(_)
            | Command::ReadOnly(_)
            | Command::Readback(_)
            | Command::ReadbackSeen(_) => false,
            Command::Volume(command) => command.changes(),
            Command::Governed(command) => command.changes(),
            Command::Offer(_)
            | Command::Adopt(_)
            | Command::Attach(_)
            | Command::Detach(_)
            | Command::HoldSet(_)
            | Command::HoldRelease(_)
            | Command::Approve(_)
            | Command::Fetch(_)
            | Command::Cancel(_)
            | Command::Pause(_)
            | Command::Resume(_)
            | Command::Describe(_)
            | Command::GroupDevices(_)
            | Command::VolumeAttach(_)
            | Command::VolumeDetach(_)
            | Command::Correct(_)
            | Command::RevokeCorrection(_)
            | Command::ConfigPatch(_)
            | Command::ConflictResolve(_) => true,
        }
    }
}

impl VolumeCommand {
    /// True for all but reading a volume's custody.
    pub(crate) const fn changes(&self) -> bool {
        match self {
            VolumeCommand::Custody(_) => false,
            VolumeCommand::Label(_)
            | VolumeCommand::CheckOut(_)
            | VolumeCommand::CheckIn(_)
            | VolumeCommand::Location(_)
            | VolumeCommand::Custodian(_) => true,
        }
    }
}

impl Governed {
    /// True for all but reading the policy and the due list.
    pub(crate) const fn changes(&self) -> bool {
        match self {
            Governed::PolicyGet | Governed::Due(_) | Governed::Certificates(_) => false,
            Governed::PolicySet(_)
            | Governed::AllowUnreachable(_)
            | Governed::Request(_)
            | Governed::Cancel(_)
            | Governed::PurgeDue(_)
            | Governed::Retention(_)
            | Governed::Issue(_)
            | Governed::Setting(_) => true,
        }
    }
}

/// The refusal of a change in read-only mode.
pub(crate) fn refusal() -> ApiError {
    ApiError::new(
        Code::ReadOnly,
        "the daemon is read-only: reads only, every change refused",
    )
}

impl Worker {
    /// `POST /v1/read_only`: a person turns the mode on or off.
    pub(crate) fn set_read_only(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: ReadOnlyBody = parse(body)?;
        if body.person.trim().is_empty() || body.reason.trim().is_empty() {
            return Err(ApiError::field("reason", "person and reason are required"));
        }
        if self.read_only != body.on {
            self.read_only = body.on;
            let kind = if body.on {
                "daemon.read_only"
            } else {
                "daemon.writable"
            };
            let data = json!({ "person": body.person, "reason": body.reason });
            let _seq = self.emit(kind, data, Some(meta))?;
        }
        Ok(json!({ "read_only": self.read_only }))
    }
}
