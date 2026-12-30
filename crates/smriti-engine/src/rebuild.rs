//! The index rebuilt from the places' files alone: every place's journal is read and merged by
//! a fresh archive, exactly as at opening, and the facts it replays are folded. Nothing is
//! written at any place.

use std::ops::ControlFlow;

use smriti_core::{
    Answer, Archive, Command, Epoch, PlaceId, Settings, SettingsDraft, Step, TimeMs,
};
use smriti_store::Place;

use crate::config::PlaceSpec;
use crate::decisions::Decisions;
use crate::engine::left_out;
use crate::error::EngineError;
use crate::ids::Sha256Chain;
use crate::index::Index;
use crate::journal;
use crate::spot::{Store, open_store, readers};

/// The writer of the rebuild's archive. It never writes; it only merges.
const REBUILD_WRITER: PlaceId = PlaceId([0xFF; 16]);
/// The instance number the places are opened with: the rebuild asks no place to hold.
const REBUILD_INSTANCE: u64 = 0;

/// Rebuilds the index from the journals at `places`, opened without writing.
pub fn rebuild_index(places: &[PlaceSpec], settings: &SettingsDraft) -> Result<Index, EngineError> {
    let mut index = Index::default();
    replay(places, settings, &mut |step| Ok(index.take_step(step)?))?;
    Ok(index)
}

/// Merges the journals at `places`, opened without writing, with a fresh archive, and gives
/// each merge step to `on_step`; a person's deferred records stay out; a stop, a fault or an
/// error of `on_step` ends the replay.
pub(crate) fn replay(
    places: &[PlaceSpec],
    settings: &SettingsDraft,
    on_step: &mut dyn FnMut(&Step) -> Result<(), EngineError>,
) -> Result<(), EngineError> {
    let stores = open_existing(places)?;
    let mut draft = settings.clone();
    draft.writer = REBUILD_WRITER;
    let checked = Settings::check(&draft).map_err(EngineError::Settings)?;
    let (mut archive, _opening) = Archive::open(checked, Sha256Chain, TimeMs(0), Epoch(1));
    let readers: Vec<&dyn Place> = readers(&stores);
    let decisions = Decisions::load(&readers)?;
    let mut failed: Option<EngineError> = None;
    journal::for_each_round(&readers, &mut |round| {
        if left_out(&decisions, &round) {
            return ControlFlow::Continue(());
        }
        let step = archive.step(TimeMs(0), &Command::Merge(round));
        match checked_step(&archive, &step).and_then(|()| on_step(&step)) {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                failed = Some(error);
                ControlFlow::Break(())
            }
        }
    })
    .map_err(EngineError::Journal)?;
    failed.map_or(Ok(()), Err)
}

/// A merge step that met no stop and no fault.
fn checked_step(archive: &Archive<Sha256Chain>, step: &Step) -> Result<(), EngineError> {
    if let Answer::Fault(fault) = step.answer {
        return Err(EngineError::Fault(fault));
    }
    if let Some(stop) = archive.stop() {
        return Err(EngineError::Stopped(stop));
    }
    Ok(())
}

/// Opens the existing places at `places` without making anything; no hold is asked. A sealed
/// place, an S3 place included, is read through its seal.
pub(crate) fn open_existing(places: &[PlaceSpec]) -> Result<Vec<Store>, EngineError> {
    places
        .iter()
        .map(|spec| open_store(spec, REBUILD_INSTANCE, false, None))
        .collect()
}
