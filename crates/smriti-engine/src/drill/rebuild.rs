//! The rebuild drill: the whole index and history made again from the places alone, into an
//! empty home, as a new machine would; each phase timed (journal merge, index build,
//! verification), the result compared with the live index's bytes, and written into a signed
//! drill record kept beside the journal. Any place may serve: a folder, a removable volume, an
//! object store; nothing is written at the places read.

use std::fs;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::{Duration, Instant};

use smriti_core::{Answer, Archive, Command, Epoch, PlaceId, Settings, Step, TimeMs};
use smriti_store::Place;

use super::hook::keep_everywhere;
use super::{DrillKey, DrillRecord, JournalHead, Selection, sign_record, verdicts};
use crate::engine::Engine;
use crate::error::EngineError;
use crate::ids::Sha256Chain;
use crate::index::Index;
use crate::journal;

/// The writer of the rebuild's archive. It never writes; it only merges.
const REBUILD_WRITER: PlaceId = PlaceId([0xFE; 16]);
/// The name of the rebuilt index file in the new home.
pub const REBUILT_INDEX_FILE: &str = "index.rebuilt";

/// Whether the rebuilt index equals the live one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebuildMatch {
    /// Byte for byte.
    Matched,
    /// The bytes differ.
    Differs,
    /// There was no live index to compare with.
    NoLiveIndex,
}

/// What a rebuild drill measured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RebuildReport {
    /// Time reading and merging the journals, in milliseconds.
    pub merge_ms: u64,
    /// Time folding the merged facts into the index.
    pub index_ms: u64,
    /// Time writing the rebuilt index to the new home and comparing it.
    pub verify_ms: u64,
    /// Objects in the rebuilt index.
    pub objects: u64,
    /// Bytes of the rebuilt index.
    pub index_bytes: u64,
    /// The comparison.
    pub matched: RebuildMatch,
}

impl Engine {
    /// Rebuilds the index from `places` alone into `empty_home` (which must exist and be
    /// empty), compares it with the live index, and keeps the signed record at every place of
    /// the engine.
    pub fn rebuild_drill(
        &self,
        places: &[&dyn Place],
        empty_home: &Path,
        key: &DrillKey,
    ) -> Result<DrillRecord, EngineError> {
        require_empty(empty_home)?;
        let started = Instant::now();
        let mut draft = self.settings.values().clone();
        draft.writer = REBUILD_WRITER;
        let settings = Settings::check(&draft).map_err(EngineError::Settings)?;
        let (index, merge, build) = rebuild(places, settings)?;
        let verify_started = Instant::now();
        let path = empty_home.join(REBUILT_INDEX_FILE);
        index.write_file(&path)?;
        let written = fs::read(&path).map_err(EngineError::home("read rebuilt index"))?;
        let live = self.core.index.bytes();
        let matched = compare(&written, &live);
        let report = RebuildReport {
            merge_ms: millis(merge),
            index_ms: millis(build),
            verify_ms: millis(verify_started.elapsed()),
            objects: u64::try_from(index.len()).unwrap_or(u64::MAX),
            index_bytes: u64::try_from(written.len()).unwrap_or(u64::MAX),
            matched,
        };
        let record = self.rebuild_record(places, report, started);
        let bytes = sign_record(&record, key);
        let _key = keep_everywhere(self, &record, &bytes)?;
        Ok(record)
    }

    fn rebuild_record(
        &self,
        places: &[&dyn Place],
        report: RebuildReport,
        started: Instant,
    ) -> DrillRecord {
        let head = self.core.archive.head().map(|link| JournalHead {
            number: link.number.0,
            hash: link.hash.0,
        });
        let places: Vec<smriti_store::PlaceId> = places.iter().map(|place| place.id()).collect();
        DrillRecord {
            verdicts: verdicts(&places, 0, &[]),
            selection: Selection::Chosen(Vec::new()),
            started_ms: 0,
            finished_ms: millis(started.elapsed()),
            journal_head: head,
            objects: Vec::new(),
            places,
            results: Vec::new(),
            rebuild: Some(report),
        }
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn compare(rebuilt: &[u8], live: &[u8]) -> RebuildMatch {
    if live.is_empty() {
        RebuildMatch::NoLiveIndex
    } else if rebuilt == live {
        RebuildMatch::Matched
    } else {
        RebuildMatch::Differs
    }
}

/// Refuses a home that is missing or holds anything.
fn require_empty(home: &Path) -> Result<(), EngineError> {
    let mut entries = fs::read_dir(home).map_err(EngineError::home("read new home"))?;
    if entries.next().is_some() {
        return Err(EngineError::Home {
            operation: "the new home is not empty",
            error: std::io::Error::from(std::io::ErrorKind::AlreadyExists),
        });
    }
    Ok(())
}

type Rebuilt = (Index, Duration, Duration);

/// Merges every place's journal into a fresh archive and folds the facts, timing each part.
fn rebuild(places: &[&dyn Place], settings: Settings) -> Result<Rebuilt, EngineError> {
    let (mut archive, _opening) = Archive::open(settings, Sha256Chain, TimeMs(0), Epoch(1));
    let mut index = Index::default();
    let mut failed: Option<EngineError> = None;
    let mut build = Duration::ZERO;
    let started = Instant::now();
    journal::for_each_round(places, &mut |round| {
        let step = archive.step(TimeMs(0), &Command::Merge(round));
        let folding = Instant::now();
        let folded = fold(&archive, &mut index, &step);
        build = build.saturating_add(folding.elapsed());
        match folded {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) => {
                failed = Some(error);
                ControlFlow::Break(())
            }
        }
    })
    .map_err(EngineError::Journal)?;
    let merge = started.elapsed().saturating_sub(build);
    failed.map_or(Ok((index, merge, build)), Err)
}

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
