//! Labels through the engine, and the queries bound to the engine's settings and clock. A label
//! change is checked against the object's labels in the index before it is given to the core,
//! so a change the fold would skip is refused here with a typed problem. The journal keeps
//! every change; `label_history` reads them back from the places' files.

use std::ops::ControlFlow;

use smriti_core::{
    Answer, Command, DomainId, EventKind, Fact, Label, LabelChange, ObjectId, RecordNo, Refused,
    changed_labels, check_change,
};

use crate::config::PlaceSpec;
use crate::engine::Engine;
use crate::error::EngineError;
use crate::pickup::Offer;
use crate::query::{
    BelowRow, GROUPS_MAX_DEFAULT, LabelRow, LossRow, OldestRow, QueryError, QueryRule,
};
use crate::rebuild::replay;

impl Engine {
    /// Offers one object with its labels. The labels are checked first against those the
    /// object may already carry, so a change that would not fit refuses the offer before
    /// anything is written. Then the offer runs until the archive has decided, and only an
    /// object it holds (accepted now or before) gets the labels, by a change journaled on its
    /// own. An object no place could take gets none. No label is sent when `labels` is empty.
    pub fn offer_labelled(
        &mut self,
        offer: Offer,
        labels: Vec<Label>,
    ) -> Result<Answer, EngineError> {
        let object = offer.object();
        let tenant = Engine::tenant_in(&labels)?;
        let change = LabelChange {
            object,
            set: labels,
            unset: Vec::new(),
        };
        if !change.set.is_empty() {
            check_change(&change.set, &[]).map_err(EngineError::Labels)?;
            let _fits =
                changed_labels(&self.labels(object), &change).map_err(EngineError::Labels)?;
        }
        self.admit(object, tenant)?;
        let answer = self.offer_admitted(offer)?;
        if change.set.is_empty() || matches!(answer, Answer::Refused(_) | Answer::Fault(_)) {
            return Ok(answer);
        }
        self.run_until_idle()?;
        // The index has a record only of an object the archive holds; one no place could take
        // has none, and gets no labels.
        if self.record(object)?.is_some() {
            let _labelled = self.relabel(change)?;
        }
        Ok(answer)
    }

    /// Changes an object's labels, journaled. A change that is not valid, or would leave the
    /// object more than the labels allowed, is refused with its problem.
    pub fn relabel(&mut self, change: LabelChange) -> Result<Answer, EngineError> {
        let _next =
            changed_labels(&self.labels(change.object), &change).map_err(EngineError::Labels)?;
        self.check_tenant_kept(&change)?;
        let command = Command::Label(change);
        let mut answer = self.core.step(&command)?;
        if answer == Answer::Refused(Refused::JournalBusy) {
            self.run_until_idle()?;
            answer = self.core.step(&command)?;
        }
        if let Answer::Refused(_) | Answer::Fault(_) = answer {
            return Err(EngineError::Refused {
                what: "label",
                answer,
            });
        }
        self.run_until_idle()?;
        Ok(answer)
    }

    /// The labels of an object, as the index has folded them; sorted by key.
    pub fn labels(&self, object: ObjectId) -> Vec<Label> {
        self.core.index.labels(object)
    }

    /// What queries judge by: the settings' level and target, and the engine's moment.
    pub fn query_rule(&self) -> QueryRule {
        let values = self.settings.values();
        QueryRule {
            level: values.count_level,
            target: values.copies_target,
            now: self.core.moment(),
        }
    }

    /// Counts and bytes by value of `key` and protection (`smriti status --by label=KEY`).
    pub fn status_by_label(
        &self,
        key: &str,
        visit: &mut dyn FnMut(&LabelRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        let bound = (self.query_rule(), GROUPS_MAX_DEFAULT);
        self.core.index.status_by_label(key, bound, visit)
    }

    /// The objects that would be lost if `node` failed (`smriti query lost-if <domain>`).
    pub fn lost_if(
        &self,
        node: DomainId,
        visit: &mut dyn FnMut(&LossRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        self.core.index.lost_if(node, (self.query_rule(), 1), visit)
    }

    /// The objects below their target, optionally only those with one label.
    pub fn below_target(
        &self,
        filter: Option<&Label>,
        visit: &mut dyn FnMut(&BelowRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        self.core
            .index
            .below_target(filter, self.query_rule(), visit)
    }

    /// The oldest check for each value of `key`.
    pub fn oldest_check_by_label(
        &self,
        key: &str,
        visit: &mut dyn FnMut(&OldestRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        let groups = GROUPS_MAX_DEFAULT;
        self.core.index.oldest_check_by_label(key, groups, visit)
    }
}

/// Every change of `object`'s labels, in journal order, read from the journals at `places`
/// alone, with the number of the record that holds it. Nothing is written at any place.
pub fn label_history(
    places: &[PlaceSpec],
    settings: &smriti_core::SettingsDraft,
    object: ObjectId,
    visit: &mut dyn FnMut(RecordNo, &LabelChange) -> ControlFlow<()>,
) -> Result<(), EngineError> {
    let mut stopped = false;
    replay(places, settings, &mut |step| {
        for event in &step.events {
            let EventKind::Replayed { number, facts, .. } = &event.kind else {
                continue;
            };
            let changes = facts.iter().filter_map(|fact| {
                let Fact::Labelled(change) = fact else {
                    return None;
                };
                (change.object == object).then_some(change)
            });
            for change in changes {
                stopped = stopped || visit(*number, change).is_break();
            }
        }
        Ok(())
    })
}
