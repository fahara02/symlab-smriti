//! Custody of removable volumes: where each one is, who keeps it, and every check-out and
//! check-in, each recorded by a person at a time in the volume log. Custody is only ever what
//! people recorded: attaching a volume somewhere never changes where it is said to be.

use std::collections::BTreeMap;

use smriti_core::PlaceId;
use smriti_layout::native::manifest::{percent_decode, percent_encode};

use crate::volume_settings::{REASON_BYTES_MAX, VolumeChange, VolumeLogEntry};

/// One change of a volume's custody.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustodyChange {
    /// Where the volume is kept (free text, such as "shelf 2, room B").
    Location {
        /// The volume.
        volume: PlaceId,
        /// Where.
        location: String,
    },
    /// The person who keeps it.
    Custodian {
        /// The volume.
        volume: PlaceId,
        /// The person's id.
        person: String,
    },
    /// The volume was taken away; the record's reason says why.
    CheckOut {
        /// The volume.
        volume: PlaceId,
        /// Who took it.
        taken_by: String,
        /// Where to.
        to: String,
    },
    /// The volume was brought back.
    CheckIn {
        /// The volume.
        volume: PlaceId,
        /// Who returned it.
        returned_by: String,
        /// Where it is kept now.
        location: String,
        /// The state it came back in.
        condition: String,
    },
}

/// A check-out not yet followed by a check-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedOut {
    /// Who took it.
    pub taken_by: String,
    /// Where to.
    pub to: String,
    /// Why.
    pub why: String,
    /// When it was recorded, in milliseconds since 1970.
    pub at_ms: u64,
    /// Who recorded it.
    pub recorded_by: String,
}

/// Where a volume is and who keeps it, as people recorded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Custody {
    /// Where it is kept, or where it was taken to while checked out.
    pub location: Option<String>,
    /// Who keeps it.
    pub custodian: Option<String>,
    /// The open check-out, if it is away.
    pub checked_out: Option<CheckedOut>,
    /// The condition noted at the last check-in.
    pub condition: Option<String>,
}

impl CustodyChange {
    /// The volume the change is about.
    pub fn volume(&self) -> PlaceId {
        match self {
            CustodyChange::Location { volume, .. }
            | CustodyChange::Custodian { volume, .. }
            | CustodyChange::CheckOut { volume, .. }
            | CustodyChange::CheckIn { volume, .. } => *volume,
        }
    }

    /// True when every text is present and at most 256 bytes.
    pub fn fits(&self) -> bool {
        self.texts()
            .iter()
            .all(|text| !text.is_empty() && text.len() <= REASON_BYTES_MAX)
    }

    fn texts(&self) -> Vec<&str> {
        match self {
            CustodyChange::Location { location, .. } => vec![location],
            CustodyChange::Custodian { person, .. } => vec![person],
            CustodyChange::CheckOut { taken_by, to, .. } => vec![taken_by, to],
            CustodyChange::CheckIn {
                returned_by,
                location,
                condition,
                ..
            } => vec![returned_by, location, condition],
        }
    }

    /// The change as one line's value.
    pub fn encode(&self) -> String {
        let name = match self {
            CustodyChange::Location { .. } => "location",
            CustodyChange::Custodian { .. } => "custodian",
            CustodyChange::CheckOut { .. } => "check-out",
            CustodyChange::CheckIn { .. } => "check-in",
        };
        let mut line = format!("{name} {}", smriti_store::to_hex(&self.volume().0));
        for text in self.texts() {
            line.push(' ');
            line.push_str(&percent_encode(text));
        }
        line
    }

    /// Reads a change written by [`CustodyChange::encode`].
    pub fn decode(name: &str, value: &str) -> Option<CustodyChange> {
        let mut parts = value.split(' ');
        let volume = PlaceId(smriti_store::ArchiveId::from_hex(parts.next()?)?.0);
        let texts: Vec<String> = parts.map(percent_decode).collect::<Option<_>>()?;
        let change = match (name, texts.as_slice()) {
            ("location", [location]) => CustodyChange::Location {
                volume,
                location: location.clone(),
            },
            ("custodian", [person]) => CustodyChange::Custodian {
                volume,
                person: person.clone(),
            },
            ("check-out", [taken_by, to]) => CustodyChange::CheckOut {
                volume,
                taken_by: taken_by.clone(),
                to: to.clone(),
            },
            ("check-in", [returned_by, location, condition]) => CustodyChange::CheckIn {
                volume,
                returned_by: returned_by.clone(),
                location: location.clone(),
                condition: condition.clone(),
            },
            _other => return None,
        };
        Some(change)
    }
}

/// The custody of every volume, folded from the log.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CustodyBook {
    volumes: BTreeMap<PlaceId, Custody>,
}

impl CustodyBook {
    /// Folds one record, if it is about custody.
    pub fn apply(&mut self, entry: &VolumeLogEntry) {
        let VolumeChange::Custody(change) = &entry.change else {
            return;
        };
        let custody = self.volumes.entry(change.volume()).or_default();
        match change {
            CustodyChange::Location { location, .. } => custody.location = Some(location.clone()),
            CustodyChange::Custodian { person, .. } => custody.custodian = Some(person.clone()),
            CustodyChange::CheckOut { taken_by, to, .. } => {
                custody.location = Some(to.clone());
                custody.checked_out = Some(CheckedOut {
                    taken_by: taken_by.clone(),
                    to: to.clone(),
                    why: entry.why.clone(),
                    at_ms: entry.at_ms,
                    recorded_by: entry.who.clone(),
                });
            }
            CustodyChange::CheckIn {
                location,
                condition,
                ..
            } => {
                custody.location = Some(location.clone());
                custody.checked_out = None;
                custody.condition = Some(condition.clone());
            }
        }
    }

    /// The custody of `volume`.
    pub fn of(&self, volume: PlaceId) -> Custody {
        self.volumes.get(&volume).cloned().unwrap_or_default()
    }

    /// The volumes checked out for at least `limit_ms` at `now_ms`, with how long.
    pub fn overdue(&self, now_ms: u64, limit_ms: u64) -> Vec<(PlaceId, u64)> {
        self.volumes
            .iter()
            .filter_map(|(volume, custody)| {
                let out = custody.checked_out.as_ref()?;
                let away = now_ms.saturating_sub(out.at_ms);
                (away >= limit_ms).then_some((*volume, away))
            })
            .collect()
    }
}
