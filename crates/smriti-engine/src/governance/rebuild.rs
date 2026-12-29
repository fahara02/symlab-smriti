//! The governance book rebuilt from the places' journals alone, as the index is: a fresh archive
//! merges every place's journal, and the facts it replays are folded. Nothing is written.

use std::ops::ControlFlow;

use smriti_core::{
    Answer, Archive, Command, Epoch, GovernanceBook, PlaceId, Settings, SettingsDraft, TimeMs,
};
use smriti_store::Place;

use crate::config::PlaceSpec;
use crate::error::EngineError;
use crate::governance::fold_book;
use crate::ids::Sha256Chain;
use crate::journal;
use crate::rebuild::open_existing;
use crate::spot::readers;

/// The writer of the rebuild's archive. It never writes; it only merges.
const REBUILD_WRITER: PlaceId = PlaceId([0xFE; 16]);

/// Rebuilds the governance book from the journals at `places`, opened without writing.
pub fn rebuild_governance(
    places: &[PlaceSpec],
    settings: &SettingsDraft,
) -> Result<GovernanceBook, EngineError> {
    let stores = open_existing(places)?;
    let mut draft = settings.clone();
    draft.writer = REBUILD_WRITER;
    let checked = Settings::check(&draft).map_err(EngineError::Settings)?;
    let (mut archive, _opening) = Archive::open(checked, Sha256Chain, TimeMs(0), Epoch(1));
    let readers: Vec<&dyn Place> = readers(&stores);
    let mut book = GovernanceBook::default();
    let mut failed: Option<EngineError> = None;
    journal::for_each_round(&readers, &mut |round| {
        let step = archive.step(TimeMs(0), &Command::Merge(round));
        if let Answer::Fault(fault) = step.answer {
            failed = Some(EngineError::Fault(fault));
            return ControlFlow::Break(());
        }
        if let Some(stop) = archive.stop() {
            failed = Some(EngineError::Stopped(stop));
            return ControlFlow::Break(());
        }
        fold_book(&mut book, &step);
        ControlFlow::Continue(())
    })
    .map_err(EngineError::Journal)?;
    failed.map_or(Ok(book), Err)
}
