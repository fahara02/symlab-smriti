//! Governance in the engine: placement policy, named holds, retention, removal flows and
//! certificates. Every command set is planned by the core's planner over the index and the
//! book; a dry run reports the plan, a real run journals its facts and approves its removals,
//! which the archive then carries out with proof. A removal wish for an object that a hold by
//! selector covers is refused at the last moment, whatever was decided before.

pub mod certify;
pub mod rebuild;

use std::path::PathBuf;

use smriti_core::{
    Answer, CalendarMs, Command, Decision, DeclaredMedia, DecodeError, DryRunReport, DueEntry,
    Estate, EventKind, GovernError, GovernanceBook, GovernanceCommand, LabelLookup, LeftOut,
    ObjectId, ObjectRecord, PlaceId, PlaceMedia, RecordSource, Refused, RemovalRule,
    SignedCertificate, Step,
};
use smriti_core::{GovernanceKey, PersonId, Reason};

use crate::engine::Engine;
use crate::error::EngineError;
use crate::index::Index;

/// Why a governance call failed. Nothing of a refused command set was journaled.
#[derive(Debug)]
#[non_exhaustive]
pub enum GovernanceError {
    /// The command set is malformed or names what is not there.
    Plan(GovernError),
    /// The archive refused a governance fact or an approval.
    Refused(Answer),
    /// The engine could not go on.
    Engine(EngineError),
    /// An index record did not read back.
    Index(DecodeError),
    /// The key file could not be used.
    KeyFile(certify::KeyFileError),
}

impl From<EngineError> for GovernanceError {
    fn from(error: EngineError) -> GovernanceError {
        GovernanceError::Engine(error)
    }
}

/// What a real run did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GovernOutcome {
    /// Facts journaled.
    pub facts: u64,
    /// Removals approved: (object, place).
    pub approvals: Vec<(ObjectId, PlaceId)>,
    /// Objects left out, with their reasons, in the order met.
    pub left_out: Vec<LeftOut>,
}

/// Folds the governance facts a step committed or replayed into the book.
pub(crate) fn fold_book(book: &mut GovernanceBook, step: &Step) {
    for event in &step.events {
        if let EventKind::Committed { facts, .. } | EventKind::Replayed { facts, .. } = &event.kind
        {
            for fact in facts {
                book.apply(fact);
            }
        }
    }
}

/// Where governance reads labels: the host's own lookup, or else the index's labels.
pub(crate) struct LabelSource<'a> {
    index: &'a Index,
    custom: Option<&'a dyn LabelLookup>,
}

impl LabelLookup for LabelSource<'_> {
    fn labels(&self, object: ObjectId) -> smriti_core::Labels {
        match self.custom {
            Some(custom) => custom.labels(object),
            None => self
                .index
                .labels(object)
                .into_iter()
                .map(|label| (label.key, label.value))
                .collect(),
        }
    }
}

/// The index read as the planner's record source. A record that does not read back is taken as
/// absent; `Engine::check_index` reports such a record.
pub(crate) struct IndexSource<'a>(pub &'a Index);

impl RecordSource for IndexSource<'_> {
    fn record(&self, object: ObjectId) -> Option<ObjectRecord> {
        self.0.record(object).ok().flatten()
    }

    fn object_ids(&self) -> Vec<ObjectId> {
        self.0.objects().collect()
    }
}

impl Engine {
    /// Sets where the labels of objects come from, for the selectors of rules and holds.
    pub fn set_label_lookup(&mut self, labels: Box<dyn LabelLookup>) {
        self.label_override = Some(labels);
    }

    /// The labels governance reads.
    pub(crate) fn label_source(&self) -> LabelSource<'_> {
        LabelSource {
            index: &self.core.index,
            custom: self.label_override.as_deref(),
        }
    }

    /// The governance book: the policy, the media of places, the named holds.
    pub fn governance(&self) -> &GovernanceBook {
        &self.core.book
    }

    /// The value of a governance setting in force (`smriti config get <key>`).
    pub fn governance_setting(&self, key: GovernanceKey) -> u64 {
        self.core.book.settings().get(key)
    }

    /// Changes a governance setting by a journaled decision; it takes effect at the next
    /// step (`smriti config set <key> <value>`).
    pub fn set_governance_setting(
        &mut self,
        (key, value): (GovernanceKey, u64),
        (by, reason): (PersonId, Reason),
        today: CalendarMs,
    ) -> Result<GovernOutcome, GovernanceError> {
        let command = GovernanceCommand::SetSetting {
            key,
            value,
            by,
            reason,
        };
        self.govern(&[command], today)
    }

    /// The places reachable now.
    fn governed_reachable(&self) -> Vec<PlaceId> {
        self.spots
            .iter()
            .filter(|spot| spot.attached)
            .map(|spot| spot.spec.id)
            .collect()
    }

    /// The home place: the writer when it is a declared place, otherwise the first place.
    fn governed_home(&self) -> PlaceId {
        let writer = self.settings.values().writer;
        if self.core.index.places().place(writer).is_some() {
            return writer;
        }
        self.spots.first().map_or(writer, |spot| spot.spec.id)
    }

    /// Guarantee 5's floor, from the settings.
    fn governed_floor(&self) -> RemovalRule {
        let values = self.settings.values();
        RemovalRule {
            devices_min: values.removal_devices_min,
            other_sites_min: values.removal_other_sites_min,
        }
    }

    /// What a governance decision reads besides the object.
    fn governed_estate<'a>(
        &'a self,
        (reachable, media): (&'a [PlaceId], &'a dyn PlaceMedia),
        today: CalendarMs,
    ) -> Estate<'a> {
        Estate {
            table: self.core.index.places(),
            book: &self.core.book,
            media,
            reachable,
            home: self.governed_home(),
            now: self.core.moment(),
            today,
            floor: self.governed_floor(),
        }
    }

    /// Reports what a command set would do, and does nothing: no fact, no wish, no write.
    pub fn dry_run(
        &self,
        commands: &[GovernanceCommand],
        today: CalendarMs,
    ) -> Result<DryRunReport, GovernanceError> {
        let reachable = self.governed_reachable();
        let media = DeclaredMedia(self.core.index.places());
        let estate = self.governed_estate((&reachable, &media), today);
        let source = IndexSource(&self.core.index);
        smriti_core::dry_run(&source, &self.label_source(), &estate, commands)
            .map_err(GovernanceError::Plan)
    }

    /// Plans a command set, journals its facts, approves its removals and runs until idle.
    pub fn govern(
        &mut self,
        commands: &[GovernanceCommand],
        today: CalendarMs,
    ) -> Result<GovernOutcome, GovernanceError> {
        let reachable = self.governed_reachable();
        let media = DeclaredMedia(self.core.index.places());
        let estate = self.governed_estate((&reachable, &media), today);
        let source = IndexSource(&self.core.index);
        let plan = smriti_core::plan_governance(&source, &self.label_source(), &estate, commands)
            .map_err(GovernanceError::Plan)?;
        for fact in &plan.facts {
            self.must_take(&Command::Govern(fact.clone()))?;
        }
        for (object, place) in &plan.approvals {
            let decision = Decision::ApproveRemoval {
                object: *object,
                place: *place,
            };
            self.must_take(&Command::Decide(decision))?;
        }
        self.run_until_idle()?;
        Ok(GovernOutcome {
            facts: u64::try_from(plan.facts.len()).unwrap_or(u64::MAX),
            approvals: plan.approvals,
            left_out: plan.left_out,
        })
    }

    /// Gives a command the archive must take; a full journal is emptied first by running.
    pub(crate) fn must_take(&mut self, command: &Command) -> Result<(), GovernanceError> {
        let mut answer = self.core.step(command)?;
        if answer == Answer::Refused(Refused::JournalBusy) {
            self.run_until_idle()?;
            answer = self.core.step(command)?;
        }
        match answer {
            Answer::Taken | Answer::AlreadyHad => Ok(()),
            Answer::Refused(_) | Answer::Fault(_) => Err(GovernanceError::Refused(answer)),
        }
    }

    /// The objects whose retention ended at `today` and that still have a copy, in order.
    pub fn due(&self, today: CalendarMs) -> Vec<DueEntry> {
        let source = IndexSource(&self.core.index);
        smriti_core::due(&source, &self.label_source(), &self.core.book, today)
    }

    /// The certificates of `object`'s finished removals, in the order issued.
    pub fn certificates(
        &self,
        object: ObjectId,
    ) -> Result<Vec<SignedCertificate>, GovernanceError> {
        let record = self
            .core
            .index
            .record(object)
            .map_err(GovernanceError::Index)?;
        Ok(record.map_or_else(Vec::new, |record| record.governance.certificates.clone()))
    }

    /// True when a named hold covers `object` now: a removal wish for it is refused.
    pub(crate) fn removal_held(&self, object: ObjectId) -> bool {
        let Ok(Some(record)) = self.core.index.record(object) else {
            return false;
        };
        let labels = self.label_source().labels(object);
        !self.core.book.blocking_holds(&record, &labels).is_empty()
    }

    /// The root folders of the places, for the key file check.
    pub(crate) fn place_roots(&self) -> Vec<PathBuf> {
        self.spots
            .iter()
            .map(|spot| spot.spec.root.clone())
            .collect()
    }
}
