//! A person's choice worked out against the journal files: which record files are written or
//! set aside, which corrections are given again, which writer takes over. Nothing is written
//! here; `resolve` carries a plan out.

use std::collections::BTreeSet;
use std::path::Path;

use smriti_core::{Decision, Fact, ObjectId, PlaceId, RecordNo, SealedRecord};
use smriti_store::{FolderPlace, FolderSetup, Key, Place};

use crate::conflicts::Found;
use crate::decisions::{self, Choice, no_key};
use crate::error::{EngineError, ResolveError};
use crate::journal;
use crate::resolve::{Change, Plan, Preview, RecordRef, empty_preview};
use crate::words::{Names, describe};

/// Works a choice out against the files, or says which choices fit.
pub(crate) fn plan(
    places: &[&dyn Place],
    found: &Found,
    choice: &Choice,
) -> Result<Plan, EngineError> {
    let kind = found.view.kind;
    if !kind.choices().contains(&choice.kind()) {
        return Err(EngineError::Resolve(ResolveError::ChoiceNotAllowed {
            id: found.view.id.clone(),
            kind,
            choice: choice.kind(),
            allowed: kind.choices().to_vec(),
        }));
    }
    match choice {
        Choice::KeepReading(place) => keep(places, found, (choice, *place), Vec::new()),
        Choice::KeepBoth => keep_both(places, found),
        Choice::ResumeAsNewWriter | Choice::Defer => Ok(hand_over(places, found, choice)),
        Choice::RestoreFromPlace(root) => restore(places, found, root),
    }
}

/// The sound readings: position, bytes, record.
fn sound(found: &Found) -> Vec<(usize, &Vec<u8>, &SealedRecord)> {
    found
        .raw
        .iter()
        .filter_map(|(position, bytes, sealed)| Some((*position, bytes, sealed.as_ref()?)))
        .collect()
}

/// Keeps the sound reading at `chosen` at every place, setting the others aside; `replay` are
/// corrections given again afterwards.
fn keep(
    places: &[&dyn Place],
    found: &Found,
    (choice, chosen): (&Choice, PlaceId),
    replay: Vec<Decision>,
) -> Result<Plan, EngineError> {
    let readings = sound(found);
    let Some((_, bytes, record)) = readings.iter().find(|(position, _, _)| {
        places
            .get(*position)
            .is_some_and(|place| place.id().0 == chosen.0)
    }) else {
        let sound_at = readings
            .iter()
            .filter_map(|(position, _, _)| places.get(*position))
            .map(|place| PlaceId(place.id().0))
            .collect();
        return Err(EngineError::Resolve(ResolveError::NoSoundReading {
            id: found.view.id.clone(),
            place: chosen,
            sound_at,
        }));
    };
    let mut preview = empty_preview(&found.view.id, choice, None);
    let changes = keep_changes(places, found, bytes, &mut preview)?;
    preview.objects_affected = differing_objects(found, record);
    preview.chain_follows = next_follows(places, found, record);
    let mut names = Names::default();
    preview.replayed = replay_facts(&replay)
        .iter()
        .map(|fact| describe(fact, places, &mut names))
        .collect();
    Ok(Plan {
        preview,
        changes,
        replay,
        named_place: Some(chosen),
    })
}

/// The changes that put `bytes` in place of every other reading, noted in `preview`.
fn keep_changes(
    places: &[&dyn Place],
    found: &Found,
    bytes: &[u8],
    preview: &mut Preview,
) -> Result<Vec<Change>, EngineError> {
    let (number, writer) = (found.view.number, found.view.writer);
    let key = journal::record_key(RecordNo(number), writer).map_err(|_key| no_key("record"))?;
    let mut changes = Vec::new();
    for (position, place) in places.iter().enumerate() {
        let at = RecordRef {
            place: PlaceId(place.id().0),
            number,
            writer,
        };
        let held = found.raw.iter().find(|(holder, _, _)| *holder == position);
        if held.is_some_and(|(_, other, _)| other.as_slice() == bytes) {
            continue;
        }
        if held.is_some() {
            changes.push(Change::SetAside {
                position,
                key: key.clone(),
            });
            preview.set_aside.push(at);
        }
        changes.push(Change::Write {
            position,
            key: key.clone(),
            bytes: bytes.to_vec(),
        });
        preview.written.push(at);
    }
    Ok(changes)
}

/// Keeps the earliest reading and gives the corrections the others add to the archive again.
fn keep_both(places: &[&dyn Place], found: &Found) -> Result<Plan, EngineError> {
    let readings = sound(found);
    let base = readings
        .iter()
        .min_by_key(|(position, _, record)| (record.record.at, *position))
        .ok_or_else(|| not_only_corrections(found))?;
    let mut replay: Vec<Decision> = Vec::new();
    for (_, _, record) in &readings {
        for fact in record
            .record
            .facts
            .iter()
            .filter(|fact| !base.2.record.facts.contains(fact))
        {
            let decision = as_decision(fact).ok_or_else(|| not_only_corrections(found))?;
            if !replay.contains(&decision) {
                replay.push(decision);
            }
        }
    }
    let chosen = places
        .get(base.0)
        .map(|place| PlaceId(place.id().0))
        .unwrap_or_default();
    keep(places, found, (&Choice::KeepBoth, chosen), replay)
}

fn not_only_corrections(found: &Found) -> EngineError {
    EngineError::Resolve(ResolveError::NotOnlyCorrections {
        id: found.view.id.clone(),
    })
}

/// A person's decision that gives a fact again.
fn as_decision(fact: &Fact) -> Option<Decision> {
    match fact {
        Fact::Linked {
            object,
            derived_from,
        } => Some(Decision::Link {
            object: *object,
            derived_from: *derived_from,
        }),
        Fact::Withdrawn { object } => Some(Decision::Withdraw { object: *object }),
        Fact::Held { object } => Some(Decision::Hold { object: *object }),
        Fact::Released { object } => Some(Decision::Release { object: *object }),
        Fact::RemovalApproved { object, place } => Some(Decision::ApproveRemoval {
            object: *object,
            place: *place,
        }),
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::PlaceDescribed(_)
        | Fact::DevicesGrouped(_)
        | Fact::Labelled(_)
        | Fact::Accepted { .. }
        | Fact::Stored { .. }
        | Fact::Checked { .. }
        | Fact::SetAside { .. }
        | Fact::Witnessed { .. }
        | Fact::Removed { .. }
        | Fact::Governance(_)
        | Fact::Corrected(_)
        | Fact::CorrectionRevoked(_) => None,
    }
}

/// The facts a list of replayed decisions stands for, to show them in words.
fn replay_facts(replay: &[Decision]) -> Vec<Fact> {
    replay
        .iter()
        .filter_map(|decision| match *decision {
            Decision::Link {
                object,
                derived_from,
            } => Some(Fact::Linked {
                object,
                derived_from,
            }),
            Decision::Withdraw { object } => Some(Fact::Withdrawn { object }),
            Decision::Hold { object } => Some(Fact::Held { object }),
            Decision::Release { object } => Some(Fact::Released { object }),
            Decision::ApproveRemoval { object, place } => {
                Some(Fact::RemovalApproved { object, place })
            }
            Decision::Resume { .. } => None,
        })
        .collect()
}

/// Objects whose facts differ between the kept reading and the others.
fn differing_objects(found: &Found, kept: &SealedRecord) -> Vec<ObjectId> {
    let mut objects = BTreeSet::new();
    for (_, _, sealed) in &found.raw {
        let facts = sealed
            .as_ref()
            .map_or(&[][..], |sealed| sealed.record.facts.as_slice());
        let only_there = facts
            .iter()
            .filter(|fact| !kept.record.facts.contains(fact));
        let only_kept = kept
            .record
            .facts
            .iter()
            .filter(|fact| !facts.contains(fact));
        objects.extend(only_there.chain(only_kept).filter_map(Fact::object));
    }
    objects.into_iter().collect()
}

/// Whether the writer's next record follows `kept`, where it can be read.
fn next_follows(places: &[&dyn Place], found: &Found, kept: &SealedRecord) -> Option<bool> {
    let next = found.view.after?;
    let key = journal::record_key(RecordNo(next), found.view.writer).ok()?;
    let holders = found.holdings.get(&(next, found.view.writer.0))?;
    let bytes = holders
        .iter()
        .find_map(|position| journal::read_record(*places.get(*position)?, &key))?;
    let record = SealedRecord::from_bytes(&bytes, &crate::ids::Sha256Chain).ok()?;
    Some(record.record.previous == Some(kept.link()))
}

/// Sets the disputed record and its writer's later ones aside (new writer), or leaves them out
/// of the merge (defer); a new writer takes over either way.
fn hand_over(places: &[&dyn Place], found: &Found, choice: &Choice) -> Plan {
    let (number, writer) = (found.view.number, found.view.writer);
    let new_writer = decisions::new_writer(writer, &found.view.id);
    let mut preview = empty_preview(&found.view.id, choice, Some(new_writer));
    let mut changes = Vec::new();
    let mut objects = BTreeSet::new();
    let behind = found
        .holdings
        .iter()
        .filter(|((at, by), _)| *by == writer.0 && *at >= number);
    for ((at, _), holders) in behind {
        let Ok(key) = journal::record_key(RecordNo(*at), writer) else {
            continue;
        };
        if *choice == Choice::Defer {
            preview.left_out = preview.left_out.saturating_add(1);
        }
        for place in holders.iter().filter_map(|position| places.get(*position)) {
            objects.extend(objects_in(*place, &key));
        }
        if *choice == Choice::ResumeAsNewWriter {
            set_aside_everywhere(
                places,
                (&key, *at, writer),
                holders,
                (&mut preview, &mut changes),
            );
        }
    }
    preview.objects_affected = objects.into_iter().collect();
    Plan {
        preview,
        changes,
        replay: Vec::new(),
        named_place: None,
    }
}

/// Notes the setting aside of one record at every place that holds it.
fn set_aside_everywhere(
    places: &[&dyn Place],
    (key, number, writer): (&Key, u64, PlaceId),
    holders: &[usize],
    (preview, changes): (&mut Preview, &mut Vec<Change>),
) {
    for position in holders {
        let place = places
            .get(*position)
            .map_or(PlaceId::default(), |place| PlaceId(place.id().0));
        preview.set_aside.push(RecordRef {
            place,
            number,
            writer,
        });
        changes.push(Change::SetAside {
            position: *position,
            key: key.clone(),
        });
    }
}

/// Copies a sound reading of the record from the place folder at `root` to every place,
/// setting the damaged readings aside.
fn restore(places: &[&dyn Place], found: &Found, root: &Path) -> Result<Plan, EngineError> {
    let id = found.view.id.clone();
    let unfit = || EngineError::Resolve(ResolveError::RestoreSourceUnfit { id: id.clone() });
    let source = FolderPlace::open(root, FolderSetup::new(0)).map_err(|_error| unfit())?;
    let (number, writer) = (found.view.number, found.view.writer);
    let key = journal::record_key(RecordNo(number), writer).map_err(|_key| no_key("record"))?;
    let bytes = journal::read_record(&source, &key).ok_or_else(unfit)?;
    let sound = SealedRecord::from_bytes(&bytes, &crate::ids::Sha256Chain)
        .is_ok_and(|sealed| (sealed.record.number.0, sealed.record.writer) == (number, writer));
    if !sound {
        return Err(unfit());
    }
    let choice = Choice::RestoreFromPlace(root.to_path_buf());
    let mut preview = empty_preview(&found.view.id, &choice, None);
    let changes = keep_changes(places, found, &bytes, &mut preview)?;
    let named_place = Some(PlaceId(source.id().0));
    Ok(Plan {
        preview,
        changes,
        replay: Vec::new(),
        named_place,
    })
}

/// The objects the record at `key` names, if it is sound.
fn objects_in(place: &dyn Place, key: &Key) -> Vec<ObjectId> {
    journal::read_record(place, key)
        .and_then(|bytes| SealedRecord::from_bytes(&bytes, &crate::ids::Sha256Chain).ok())
        .map(|record| {
            record
                .record
                .facts
                .iter()
                .filter_map(Fact::object)
                .collect()
        })
        .unwrap_or_default()
}
