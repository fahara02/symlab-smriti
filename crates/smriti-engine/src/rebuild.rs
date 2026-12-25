//! The index rebuilt from the places' files alone: every place's journal is read and merged by
//! a fresh archive, exactly as at opening, and the facts it replays are folded. Nothing is
//! written at any place.

use std::ops::ControlFlow;

use smriti_core::{
    Answer, Archive, Command, Epoch, PlaceId, Settings, SettingsDraft, Step, TimeMs,
};
use smriti_store::{FolderPlace, FolderSetup, Place};

use crate::config::PlaceSpec;
use crate::engine::as_place;
use crate::error::EngineError;
use crate::ids::Sha256Chain;
use crate::index::Index;
use crate::journal;

/// The writer of the rebuild's archive. It never writes; it only merges.
const REBUILD_WRITER: PlaceId = PlaceId([0xFF; 16]);
/// The instance number the places are opened with: the rebuild asks no place to hold.
const REBUILD_INSTANCE: u64 = 0;

/// Rebuilds the index from the journals at `places`, opened without writing.
pub fn rebuild_index(places: &[PlaceSpec], settings: &SettingsDraft) -> Result<Index, EngineError> {
    let folders = places
        .iter()
        .map(|spec| {
            FolderPlace::open(&spec.root, FolderSetup::new(REBUILD_INSTANCE)).map_err(|error| {
                EngineError::Place {
                    place: spec.id,
                    error,
                }
            })
        })
        .collect::<Result<Vec<FolderPlace>, EngineError>>()?;
    let mut draft = settings.clone();
    draft.writer = REBUILD_WRITER;
    let checked = Settings::check(&draft).map_err(EngineError::Settings)?;
    let (mut archive, _opening) = Archive::open(checked, Sha256Chain, TimeMs(0), Epoch(1));
    let readers: Vec<&dyn Place> = folders.iter().map(as_place).collect();
    let mut index = Index::default();
    let mut failed: Option<EngineError> = None;
    journal::for_each_round(&readers, &mut |round| {
        let step = archive.step(TimeMs(0), &Command::Merge(round));
        match fold(&archive, &mut index, &step) {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                failed = Some(error);
                ControlFlow::Break(())
            }
        }
    })
    .map_err(EngineError::Journal)?;
    failed.map_or(Ok(index), Err)
}

/// Folds one merge step's replayed facts; a stop or a fault ends the rebuild.
fn fold(archive: &Archive<Sha256Chain>, index: &mut Index, step: &Step) -> Result<(), EngineError> {
    if let Answer::Fault(fault) = step.answer {
        return Err(EngineError::Fault(fault));
    }
    if let Some(stop) = archive.stop() {
        return Err(EngineError::Stopped(stop));
    }
    index.take_step(step)?;
    Ok(())
}
