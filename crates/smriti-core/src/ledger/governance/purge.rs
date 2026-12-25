//! The holding area: an authorized removal waits there, its copies out of every count and view,
//! until its wait ends; a person may cancel it meanwhile. Then its purge begins only if its
//! proof holds again at that moment: no hold, no protective rule, the approvers, every copy
//! reachable, and for leaving, the copies elsewhere. The core then checks guarantee 5's
//! witnesses afresh at the removal itself.

use crate::base::ids::{ObjectId, PlaceId};
use crate::ledger::governance::authorize::{RemovalAsk, authorize};
use crate::ledger::governance::estate::Estate;
use crate::ledger::governance::planner::{GovernError, GovernanceCommand, LeftOut, Planner};
use crate::model::governance::fact::GovernanceFact;

impl Planner<'_> {
    /// Begins the purge of `object`'s copies at `places`: journals it and asks the removals.
    pub(super) fn start_purge(&mut self, object: ObjectId, places: &[PlaceId]) {
        let at = self.base.today;
        self.add(GovernanceFact::PurgeStarted { object, at });
        for place in places {
            self.out.approvals.push((object, *place));
        }
    }

    /// Cancels a removal waiting in the holding area.
    pub(super) fn cancel(&mut self, command: &GovernanceCommand) -> Result<(), GovernError> {
        let GovernanceCommand::CancelRemoval { object, by, reason } = command else {
            return Ok(());
        };
        let waiting = self.record(*object).is_some_and(|record| {
            record.governance.authorization.is_some() && record.governance.purge_started.is_none()
        });
        if !waiting {
            return Err(GovernError::NothingToCancel(*object));
        }
        self.add(GovernanceFact::RemovalCancelled {
            object: *object,
            by: by.clone(),
            reason: reason.clone(),
            at: self.base.today,
        });
        Ok(())
    }

    /// Begins the purge of every removal whose wait ended and whose proof holds again.
    pub(super) fn purge_due(&mut self) {
        for object in self.source.object_ids() {
            self.purge_one(object);
        }
    }

    /// Begins the purge of one object's removal if it is due and its proof holds again.
    fn purge_one(&mut self, object: ObjectId) {
        let Some(record) = self.record(object) else {
            return;
        };
        let Some(authorization) = record.governance.authorization.clone() else {
            return;
        };
        let due = authorization.purge_not_before <= self.base.today;
        if !due || record.governance.purge_started.is_some() {
            return;
        }
        let mut fresh = record.clone();
        fresh.governance.authorization = None;
        let ask = RemovalAsk {
            object,
            cause: authorization.cause,
            approvers: authorization.approvers.clone(),
            unreachable_override: authorization.unreachable_override.clone(),
        };
        let labels = self.labels.labels(object);
        let estate = Estate {
            book: &self.out.book,
            ..self.base
        };
        match authorize(&fresh, &labels, &estate, &ask) {
            Ok(again) => {
                let places: Vec<PlaceId> = authorization
                    .places
                    .iter()
                    .copied()
                    .filter(|place| again.places.contains(place))
                    .collect();
                self.start_purge(object, &places);
            }
            Err(reason) => self.out.left_out.push(LeftOut { object, reason }),
        }
    }
}
