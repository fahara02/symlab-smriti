//! Governance commands turned into facts. The same planner serves the real run and the dry run:
//! it reads the index through `RecordSource`, keeps every change in a working copy (the book and
//! the records it touched, with removals already counted), and gives the facts to journal, the
//! removals to approve and the objects left out with their reasons. It writes nothing; the
//! engine journals the plan, or, for a dry run, only reports it.

use std::collections::BTreeMap;

use crate::base::ids::{ObjectId, PlaceId};
use crate::ledger::governance::authorize::{LeftOutReason, RemovalAsk, authorize};
use crate::ledger::governance::book::{GovernanceBook, HoldKey};
use crate::ledger::governance::estate::{Estate, effective, gone};
use crate::model::fact::Fact;
use crate::model::governance::fact::{GovernanceFact, HoldScope, RetentionSource};
use crate::model::governance::policy::{Policy, PolicyProblem};
use crate::model::governance::selector::{LabelLookup, SelectorProblem};
use crate::model::governance::settings::{GovernanceKey, GovernanceSettingProblem};
use crate::model::governance::words::{CalendarMs, HoldName, PersonId, Reason};
use crate::model::object::{CopyState, ObjectRecord};

/// Where the planner reads object records: the index.
pub trait RecordSource {
    /// The record of `object`, if there is one.
    fn record(&self, object: ObjectId) -> Option<ObjectRecord>;
    /// Every object's id, in order.
    fn object_ids(&self) -> Vec<ObjectId>;
}

/// A governance command, as a person gives it through the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GovernanceCommand {
    /// Set the whole policy.
    SetPolicy {
        /// The policy.
        policy: Policy,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Set a named hold.
    SetHold {
        /// Its name.
        name: HoldName,
        /// What it covers.
        scope: HoldScope,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Release a named hold.
    ReleaseHold {
        /// Its name.
        name: HoldName,
        /// What it covers.
        scope: HoldScope,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Set an object's retention end.
    SetRetention {
        /// The object.
        object: ObjectId,
        /// When its retention ends.
        until: CalendarMs,
        /// Who.
        by: PersonId,
    },
    /// Change a governance setting.
    SetSetting {
        /// The setting.
        key: GovernanceKey,
        /// Its new value.
        value: u64,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Allow, or forbid, removals that go on although a copy is unreachable.
    SetUnreachableOverride {
        /// True to allow.
        allowed: bool,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Cancel an authorized removal while it waits in the holding area.
    CancelRemoval {
        /// The object.
        object: ObjectId,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// Purge every authorized removal whose wait in the holding area has ended, its proof
    /// checked again now.
    PurgeDue,
    /// Give every object with no retention end the one its first matching rule gives.
    ApplyRetentionPolicy,
    /// Remove: at the end of the retention, or to leave a place.
    Remove(RemovalAsk),
}

/// Why a command set was refused as a whole. Nothing of it was journaled.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovernError {
    /// The policy is out of its limits.
    Policy(PolicyProblem),
    /// A hold's selector is out of its limits.
    Selector(SelectorProblem),
    /// No such object.
    UnknownObject(ObjectId),
    /// A hold of that name and scope is in force already.
    HoldExists(HoldName),
    /// No hold of that name and scope is in force.
    HoldNotFound(HoldName),
    /// The book holds as many holds as the setting `governance.holds_max` allows.
    TooManyHolds,
    /// More approvers in one removal than the setting `governance.approvers_max` allows.
    TooManyApprovers,
    /// A removal asks to go on without unreachable copies, and the setting
    /// `allow_unreachable_override` is false.
    OverrideNotAllowed,
    /// No removal of the object waits in the holding area.
    NothingToCancel(ObjectId),
    /// A setting's value out of its range.
    Setting(GovernanceSettingProblem),
}

/// An object left out of a removal, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeftOut {
    /// The object.
    pub object: ObjectId,
    /// Why.
    pub reason: LeftOutReason,
}

/// What a command set comes to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Plan {
    /// The facts to journal, in order.
    pub facts: Vec<GovernanceFact>,
    /// Copies an authorized removal takes out of every count, now or after the holding area.
    pub held_for_purge: Vec<(ObjectId, PlaceId)>,
    /// The removals to approve now, their purge begun: (object, place).
    pub approvals: Vec<(ObjectId, PlaceId)>,
    /// Objects left out, in the order met.
    pub left_out: Vec<LeftOut>,
    /// The records the plan changed, as they would be after it, removals counted.
    pub changed: BTreeMap<ObjectId, ObjectRecord>,
    /// The book as it would be after it.
    pub book: GovernanceBook,
}

/// Plans a command set over the index and the book in `estate`.
///
/// # Errors
/// The first command that is malformed or names what is not there; then nothing is planned.
pub fn plan(
    source: &dyn RecordSource,
    labels: &dyn LabelLookup,
    estate: &Estate<'_>,
    commands: &[GovernanceCommand],
) -> Result<Plan, GovernError> {
    let mut planner = Planner {
        source,
        labels,
        base: *estate,
        out: Plan {
            book: estate.book.clone(),
            ..Plan::default()
        },
    };
    for command in commands {
        planner.take(command)?;
    }
    Ok(planner.out)
}

/// The planner's working state.
pub(super) struct Planner<'a> {
    pub(super) source: &'a dyn RecordSource,
    pub(super) labels: &'a dyn LabelLookup,
    pub(super) base: Estate<'a>,
    pub(super) out: Plan,
}

impl Planner<'_> {
    /// The record as the plan has it so far.
    pub(super) fn record(&self, object: ObjectId) -> Option<ObjectRecord> {
        match self.out.changed.get(&object) {
            Some(record) => Some(record.clone()),
            None => self.source.record(object),
        }
    }

    /// Adds a fact and applies it to the working copy.
    pub(super) fn add(&mut self, fact: GovernanceFact) {
        let wrapped = Fact::Governance(Box::new(fact.clone()));
        self.out.book.apply(&wrapped);
        if let Some(object) = fact.object()
            && let Some(mut record) = self.record(object)
        {
            record.apply(&wrapped);
            let _before = self.out.changed.insert(object, record);
        }
        self.out.facts.push(fact);
    }

    /// Plans one command.
    fn take(&mut self, command: &GovernanceCommand) -> Result<(), GovernError> {
        match command {
            GovernanceCommand::SetPolicy { policy, by, reason } => {
                self.set_policy(policy, (by, reason))?;
            }
            GovernanceCommand::SetHold { .. } | GovernanceCommand::ReleaseHold { .. } => {
                self.hold(command)?;
            }
            GovernanceCommand::SetRetention { object, until, by } => {
                if self.record(*object).is_none() {
                    return Err(GovernError::UnknownObject(*object));
                }
                let source = RetentionSource::Person(by.clone());
                let (object, until) = (*object, *until);
                self.add(GovernanceFact::RetentionSet {
                    object,
                    until,
                    source,
                });
            }
            GovernanceCommand::SetUnreachableOverride {
                allowed,
                by,
                reason,
            } => self.add(GovernanceFact::OverrideSetting {
                allowed: *allowed,
                by: by.clone(),
                reason: reason.clone(),
            }),
            GovernanceCommand::SetSetting { .. } => self.setting(command)?,
            GovernanceCommand::CancelRemoval { .. } => self.cancel(command)?,
            GovernanceCommand::PurgeDue => self.purge_due(),
            GovernanceCommand::ApplyRetentionPolicy => self.apply_retention(),
            GovernanceCommand::Remove(ask) => self.remove(ask)?,
        }
        Ok(())
    }

    /// Plans a policy set.
    fn set_policy(
        &mut self,
        policy: &Policy,
        (by, reason): (&PersonId, &Reason),
    ) -> Result<(), GovernError> {
        policy.check().map_err(GovernError::Policy)?;
        if policy.rules.len() > self.limit(GovernanceKey::RulesMax) {
            return Err(GovernError::Policy(PolicyProblem::TooManyRules));
        }
        self.add(GovernanceFact::PolicySet {
            policy: policy.clone(),
            by: by.clone(),
            reason: reason.clone(),
        });
        Ok(())
    }

    /// A limit from the settings in force, as a length.
    fn limit(&self, key: GovernanceKey) -> usize {
        usize::try_from(self.out.book.settings().get(key)).unwrap_or(usize::MAX)
    }

    /// Plans a setting changed.
    fn setting(&mut self, command: &GovernanceCommand) -> Result<(), GovernError> {
        if let GovernanceCommand::SetSetting {
            key,
            value,
            by,
            reason,
        } = command
        {
            key.check(*value).map_err(GovernError::Setting)?;
            self.add(GovernanceFact::SettingSet {
                key: *key,
                value: *value,
                by: by.clone(),
                reason: reason.clone(),
                at: self.base.today,
            });
        }
        Ok(())
    }

    /// Plans a hold set or released.
    fn hold(&mut self, command: &GovernanceCommand) -> Result<(), GovernError> {
        let (setting, name, scope, by, reason) = match command {
            GovernanceCommand::SetHold {
                name,
                scope,
                by,
                reason,
            } => (true, name, scope, by, reason),
            GovernanceCommand::ReleaseHold {
                name,
                scope,
                by,
                reason,
            } => (false, name, scope, by, reason),
            GovernanceCommand::SetPolicy { .. }
            | GovernanceCommand::SetRetention { .. }
            | GovernanceCommand::SetUnreachableOverride { .. }
            | GovernanceCommand::SetSetting { .. }
            | GovernanceCommand::CancelRemoval { .. }
            | GovernanceCommand::PurgeDue
            | GovernanceCommand::ApplyRetentionPolicy
            | GovernanceCommand::Remove(_) => return Ok(()),
        };
        self.check_scope(scope)?;
        let key = HoldKey {
            name: name.clone(),
            scope: scope.clone(),
        };
        let fact = hold_fact(
            setting,
            key.clone(),
            (by.clone(), reason.clone()),
            self.base.today,
        );
        self.check_hold(setting, &key)?;
        self.add(fact);
        Ok(())
    }

    /// Checks what a hold covers.
    fn check_scope(&self, scope: &HoldScope) -> Result<(), GovernError> {
        match scope {
            HoldScope::Object(object) => self
                .record(*object)
                .map(|_| ())
                .ok_or(GovernError::UnknownObject(*object)),
            HoldScope::Selector(selector) => selector.check().map_err(GovernError::Selector),
        }
    }

    /// Checks that a hold set is new and has room, and that a hold released is in force.
    fn check_hold(&self, setting: bool, key: &HoldKey) -> Result<(), GovernError> {
        let present = self.out.book.has_hold(key);
        if setting && present {
            return Err(GovernError::HoldExists(key.name.clone()));
        }
        let holds_max = self.limit(GovernanceKey::HoldsMax);
        if setting && self.out.book.hold_count() >= holds_max {
            return Err(GovernError::TooManyHolds);
        }
        if !setting && !present {
            return Err(GovernError::HoldNotFound(key.name.clone()));
        }
        Ok(())
    }

    /// Gives each object without a retention end the one of its first matching rule.
    fn apply_retention(&mut self) {
        let policy = self.out.book.policy().clone();
        for object in self.source.object_ids() {
            let Some(record) = self.record(object) else {
                continue;
            };
            if gone(&record) || record.governance.retention_until.is_some() {
                continue;
            }
            let labels = self.labels.labels(object);
            let Some((rule, duration)) = effective(&policy, &labels).retain else {
                continue;
            };
            let until = self.base.today.plus(duration.0);
            let source = RetentionSource::Rule(rule);
            self.add(GovernanceFact::RetentionSet {
                object,
                until,
                source,
            });
        }
    }

    /// Plans a removal: authorized, or left out with its reason.
    fn remove(&mut self, ask: &RemovalAsk) -> Result<(), GovernError> {
        if ask.approvers.len() > self.limit(GovernanceKey::ApproversMax) {
            return Err(GovernError::TooManyApprovers);
        }
        if ask.unreachable_override.is_some() && !self.out.book.allow_unreachable_override() {
            return Err(GovernError::OverrideNotAllowed);
        }
        let object = ask.object;
        let Some(record) = self.record(object) else {
            let reason = LeftOutReason::UnknownObject;
            self.out.left_out.push(LeftOut { object, reason });
            return Ok(());
        };
        let labels = self.labels.labels(object);
        let estate = Estate {
            book: &self.out.book,
            ..self.base
        };
        match authorize(&record, &labels, &estate, ask) {
            Ok(authorization) => {
                let places = authorization.places.clone();
                let due = authorization.purge_not_before <= self.base.today;
                self.add(GovernanceFact::RemovalAuthorized {
                    object,
                    authorization,
                });
                self.count_removed(object, &places);
                if due {
                    self.start_purge(object, &places);
                }
            }
            Err(reason) => self.out.left_out.push(LeftOut { object, reason }),
        }
        Ok(())
    }

    /// Notes removals to approve, and counts their copies as removed in the working copy.
    fn count_removed(&mut self, object: ObjectId, places: &[PlaceId]) {
        self.out
            .held_for_purge
            .extend(places.iter().map(|place| (object, *place)));
        if let Some(record) = self.out.changed.get_mut(&object) {
            for copy in &mut record.copies {
                if places.contains(&copy.place) {
                    copy.state = CopyState::Removed;
                }
            }
        }
    }
}

/// The fact of a hold set or released.
fn hold_fact(
    setting: bool,
    key: HoldKey,
    (by, reason): (PersonId, Reason),
    at: CalendarMs,
) -> GovernanceFact {
    let HoldKey { name, scope } = key;
    if setting {
        GovernanceFact::HoldSet {
            name,
            scope,
            by,
            reason,
            at,
        }
    } else {
        GovernanceFact::HoldReleased {
            name,
            scope,
            by,
            reason,
            at,
        }
    }
}
