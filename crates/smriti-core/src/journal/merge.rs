//! The streaming merge of every place's journal at opening (guarantee 7). The edge sends one
//! round per (record number, writer), in that order, with every place's reading of it. A
//! reading that is torn or edited is left out; readings that differ stop for a person; a record
//! whose writer's record before it is missing everywhere is a gap: it and what follows are
//! held, and the merge stops for a person. An old disk's journal is a shorter prefix, so the
//! newest journal wins without a conflict. Memory: one link per writer.

use std::collections::BTreeMap;

use crate::base::hash::ChainHash;
use crate::base::ids::PlaceId;
use crate::base::units::RecordNo;
use crate::model::command::Candidate;
use crate::model::event::Stop;
use crate::model::outcome::Failure;
use crate::model::record::{Link, RecordError, SealedRecord};

/// What one round gave.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundOutcome {
    /// The record is taken: its facts count.
    Taken(SealedRecord),
    /// No reading was sound: a torn last record. Nothing is taken.
    Skipped,
    /// The merge stops for a person.
    Stop(Stop),
}

/// The merge's state: the last record taken of each writer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merge {
    writers: BTreeMap<PlaceId, Link>,
    last_round: Option<(RecordNo, PlaceId)>,
}

impl Merge {
    /// True when `number, writer` comes after the last round, as the edge must send them.
    #[must_use]
    pub fn in_order(&self, number: RecordNo, writer: PlaceId) -> bool {
        self.last_round.is_none_or(|last| last < (number, writer))
    }

    /// Notes a round held by a stop, so the order is still checked.
    pub fn hold(&mut self, number: RecordNo, writer: PlaceId) {
        self.last_round = Some((number, writer));
    }

    /// Takes one round, with the readings it left out.
    pub fn round(
        &mut self,
        (number, writer): (RecordNo, PlaceId),
        candidates: &[Candidate],
        hasher: &dyn ChainHash,
    ) -> (RoundOutcome, Vec<Failure>) {
        let mut failures = Vec::new();
        let sound = sound_readings((number, writer), candidates, hasher, &mut failures);
        (self.take((number, writer), &sound), failures)
    }

    /// Takes the sound readings of one round.
    fn take(
        &mut self,
        (number, writer): (RecordNo, PlaceId),
        sound: &[SealedRecord],
    ) -> RoundOutcome {
        self.last_round = Some((number, writer));
        let Some(first) = sound.first() else {
            return RoundOutcome::Skipped;
        };
        if sound.iter().any(|reading| reading.hash != first.hash) {
            return RoundOutcome::Stop(Stop::Conflict { number, writer });
        }
        let last = self.writers.get(&writer).copied();
        match (first.record.previous, last) {
            (previous, last) if previous == last => {}
            (Some(previous), None) => return gap(writer, previous),
            (Some(previous), Some(last)) if previous.number > last.number => {
                return gap(writer, previous);
            }
            (Some(_) | None, Some(_)) => {
                return RoundOutcome::Stop(Stop::Conflict { number, writer });
            }
            (None, None) => {}
        }
        let _before = self.writers.insert(writer, first.link());
        RoundOutcome::Taken(first.clone())
    }
}

/// The stop for a missing record before `previous`'s successor.
fn gap(writer: PlaceId, previous: Link) -> RoundOutcome {
    RoundOutcome::Stop(Stop::Gap {
        writer,
        missing: previous.number,
    })
}

/// The readings that are sound records of the claimed number and writer.
fn sound_readings(
    claim: (RecordNo, PlaceId),
    candidates: &[Candidate],
    hasher: &dyn ChainHash,
    failures: &mut Vec<Failure>,
) -> Vec<SealedRecord> {
    let mut sound = Vec::new();
    for candidate in candidates {
        let read = SealedRecord::from_bytes(&candidate.bytes, hasher).and_then(|sealed| {
            let claimed = (sealed.record.number, sealed.record.writer) == claim;
            if claimed {
                Ok(sealed)
            } else {
                Err(RecordError::WrongClaim)
            }
        });
        match read {
            Ok(sealed) => sound.push(sealed),
            Err(error) => failures.push(Failure::BadCandidate {
                place: candidate.place,
                error,
            }),
        }
    }
    sound
}
