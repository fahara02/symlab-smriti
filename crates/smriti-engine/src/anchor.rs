//! Opening against the anchored head. Before anything is written, the journal at the places is
//! compared with the head file: the anchored record must be there with the same hash. A journal
//! behind the head, a missing anchored record, or another chain under its name is refused with
//! a [`HeadSituation`], each with the [`HeadChoice`]s a person may make; nothing is guessed.

use std::path::Path;

use smriti_core::RecordHash;

use crate::clock::HostClock;
use crate::config::{EngineConfig, PlaceSpec};
use crate::engine::Engine;
use crate::error::EngineError;
use crate::head::{HeadFile, HeadMark, HeadRead, JournalView};

/// Where the journal stands against a head that it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadStanding {
    /// No head file and no journal: a new archive.
    Fresh,
    /// The newest record is the anchored one.
    Matches(HeadMark),
    /// The journal holds the anchored record and newer ones (a crash after a commit, before
    /// the head's write).
    Ahead {
        /// The anchored record.
        head: HeadMark,
        /// The newest record of the journal.
        journal: HeadMark,
    },
}

/// Why the journal does not reach the head. A closed set; each has its allowed choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadSituation {
    /// A journal exists and the head file does not.
    HeadMissing {
        /// The newest record of the journal.
        journal: HeadMark,
    },
    /// The head file cannot be read.
    HeadUnreadable {
        /// The newest record of the journal, if there is one.
        journal: Option<HeadMark>,
    },
    /// The journal ends before the anchored record: newer records were lost.
    JournalBehind {
        /// The anchored record.
        head: HeadMark,
        /// The newest record of the journal, if there is one.
        journal: Option<HeadMark>,
    },
    /// The journal goes past the anchored record's number, but the record itself is gone.
    RecordMissing {
        /// The anchored record.
        head: HeadMark,
        /// The newest record of the journal.
        journal: HeadMark,
    },
    /// A record of the anchored number and writer is there with another hash: another chain.
    DifferentChain {
        /// The anchored record.
        head: HeadMark,
        /// The hash found.
        found: RecordHash,
    },
}

/// What a person may decide about a [`HeadSituation`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum HeadChoice {
    /// Bring back the lost records (from another copy of the archive), then open again.
    RestoreJournal,
    /// Bring back the head file (from where it was kept), then open again.
    RestoreHeadFile,
    /// These places hold another archive: open the right one instead.
    OpenOtherArchive,
    /// Take the journal as it is now and anchor the head at its newest record. What the head
    /// knew beyond it is given up, by this person's decision.
    AcceptJournal,
}

/// What resolving a situation did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeadResolution {
    /// The head now names the journal's newest record (none: the head file was removed).
    ReAnchored(Option<HeadMark>),
    /// Nothing was changed here: do what the choice says, then open again.
    DoThenOpen(HeadChoice),
}

impl HeadSituation {
    /// The choices allowed in this situation.
    pub fn choices(&self) -> &'static [HeadChoice] {
        match self {
            HeadSituation::HeadMissing { .. } | HeadSituation::HeadUnreadable { .. } => {
                &[HeadChoice::RestoreHeadFile, HeadChoice::AcceptJournal]
            }
            HeadSituation::JournalBehind { .. } | HeadSituation::DifferentChain { .. } => &[
                HeadChoice::RestoreJournal,
                HeadChoice::OpenOtherArchive,
                HeadChoice::AcceptJournal,
            ],
            HeadSituation::RecordMissing { .. } => {
                &[HeadChoice::RestoreJournal, HeadChoice::AcceptJournal]
            }
        }
    }
}

/// Compares the journal at `places` with the head file; nothing is written.
///
/// # Errors
/// [`EngineError::Head`] with the situation when the journal does not reach the head;
/// [`EngineError::Place`], [`EngineError::Journal`] or [`EngineError::Home`] when the files
/// cannot be read.
pub fn check_head(places: &[PlaceSpec], file: &HeadFile) -> Result<HeadStanding, EngineError> {
    let journal = JournalView::open(places)?;
    let newest = journal.newest();
    let head = match file.read()? {
        HeadRead::Absent => {
            return match newest {
                None => Ok(HeadStanding::Fresh),
                Some(journal) => Err(head_error(HeadSituation::HeadMissing { journal })),
            };
        }
        HeadRead::Unreadable => {
            return Err(head_error(HeadSituation::HeadUnreadable {
                journal: newest,
            }));
        }
        HeadRead::Mark(head) => head,
    };
    judge(&journal, head, newest)
}

/// Judges a readable head against the journal.
fn judge(
    journal: &JournalView,
    head: HeadMark,
    newest: Option<HeadMark>,
) -> Result<HeadStanding, EngineError> {
    let anchored = journal.sound((head.number.0, head.writer.0));
    match (anchored, newest) {
        (Some(sealed), Some(journal)) if sealed.hash == head.hash => Ok(if journal == head {
            HeadStanding::Matches(head)
        } else {
            HeadStanding::Ahead { head, journal }
        }),
        (Some(sealed), _) => Err(head_error(HeadSituation::DifferentChain {
            head,
            found: sealed.hash,
        })),
        (None, Some(journal)) if journal.number > head.number => {
            Err(head_error(HeadSituation::RecordMissing { head, journal }))
        }
        (None, journal) => Err(head_error(HeadSituation::JournalBehind { head, journal })),
    }
}

/// The error for a situation.
fn head_error(situation: HeadSituation) -> EngineError {
    EngineError::Head(Box::new(situation))
}

/// Carries out a person's choice about `seen`, after checking that the situation is still the
/// one they saw and that the choice is allowed in it.
///
/// # Errors
/// [`EngineError::HeadChoiceNotAllowed`] for a choice the situation does not allow;
/// [`EngineError::HeadChanged`] when the files no longer show `seen`.
pub fn resolve_head(
    places: &[PlaceSpec],
    file: &HeadFile,
    seen: &HeadSituation,
    choice: HeadChoice,
) -> Result<HeadResolution, EngineError> {
    if !seen.choices().contains(&choice) {
        return Err(EngineError::HeadChoiceNotAllowed {
            situation: Box::new(*seen),
            choice,
        });
    }
    let now = match check_head(places, file) {
        Err(EngineError::Head(now)) => Some(*now),
        Err(error) => return Err(error),
        Ok(_standing) => None,
    };
    if now != Some(*seen) {
        return Err(EngineError::HeadChanged {
            seen: Box::new(*seen),
            now: now.map(Box::new),
        });
    }
    if choice != HeadChoice::AcceptJournal {
        return Ok(HeadResolution::DoThenOpen(choice));
    }
    let newest = JournalView::open(places)?.newest();
    match &newest {
        Some(mark) => file.write(mark)?,
        None => file.remove()?,
    }
    Ok(HeadResolution::ReAnchored(newest))
}

impl Engine {
    /// Opens as [`Engine::open`] does, after [`check_head`] found that the journal reaches the
    /// head file at `head`; from then on the head file follows every commit.
    ///
    /// # Errors
    /// [`EngineError::Head`] with the situation, before anything is written, when the journal
    /// does not reach the head; any error of [`Engine::open`].
    pub fn open_anchored(
        config: &EngineConfig,
        clock: Box<dyn HostClock>,
        head: &Path,
    ) -> Result<Engine, EngineError> {
        let file = HeadFile::new(head);
        let _standing = check_head(&config.places, &file)?;
        let engine = Engine::open_with(config, clock, Some(file.clone()))?;
        if let Some(mark) = engine.core.latest {
            file.write(&mark)?;
        }
        Ok(engine)
    }
}
