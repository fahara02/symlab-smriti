//! The governance book: the archive-wide part of governance, folded from the journal's
//! governance facts. It holds the policy in force and every named
//! hold with who set it, why and when. An object's own part (its holds by name, retention,
//! authorization, certificates) is in its record. Like the index, the book is a cache: the
//! journal alone rebuilds it, byte for byte.

use std::collections::BTreeMap;

use crate::encoding::writer::{Encode, Encoder};
use crate::model::fact::Fact;
use crate::model::governance::fact::{GovernanceFact, HoldScope};
use crate::model::governance::policy::Policy;
use crate::model::governance::selector::Labels;
use crate::model::governance::settings::{GovernanceKey, GovernanceSettings};
use crate::model::governance::words::{CalendarMs, HoldName, PersonId, Reason};
use crate::model::object::ObjectRecord;

/// Who set a hold, why and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldInfo {
    /// Who.
    pub by: PersonId,
    /// Why.
    pub reason: Reason,
    /// When.
    pub at: CalendarMs,
}

/// One named hold.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HoldKey {
    /// Its name.
    pub name: HoldName,
    /// What it covers.
    pub scope: HoldScope,
}

/// The archive-wide governance state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GovernanceBook {
    policy: Policy,
    holds: BTreeMap<HoldKey, HoldInfo>,
    settings: GovernanceSettings,
}

impl GovernanceBook {
    /// Folds one committed fact; facts of other kinds change nothing.
    pub fn apply(&mut self, fact: &Fact) {
        let Fact::Governance(fact) = fact else {
            return;
        };
        match fact.as_ref() {
            GovernanceFact::PolicySet { policy, .. } => self.policy = policy.clone(),
            GovernanceFact::OverrideSetting { allowed, .. } => {
                let key = GovernanceKey::AllowUnreachableOverride;
                let _in_range = self.settings.set(key, u64::from(*allowed));
            }
            GovernanceFact::SettingSet { key, value, .. } => {
                let _in_range = self.settings.set(*key, *value);
            }
            GovernanceFact::HoldSet { .. } => self.set_hold(fact),
            GovernanceFact::HoldReleased { name, scope, .. } => {
                let key = HoldKey {
                    name: name.clone(),
                    scope: scope.clone(),
                };
                let _before = self.holds.remove(&key);
            }
            GovernanceFact::RetentionSet { .. }
            | GovernanceFact::RemovalAuthorized { .. }
            | GovernanceFact::CertificateIssued { .. }
            | GovernanceFact::RemovalCancelled { .. }
            | GovernanceFact::PurgeStarted { .. } => {}
        }
    }

    /// Takes a hold set.
    fn set_hold(&mut self, fact: &GovernanceFact) {
        if let GovernanceFact::HoldSet {
            name,
            scope,
            by,
            reason,
            at,
        } = fact
        {
            let key = HoldKey {
                name: name.clone(),
                scope: scope.clone(),
            };
            let info = HoldInfo {
                by: by.clone(),
                reason: reason.clone(),
                at: *at,
            };
            let _before = self.holds.insert(key, info);
        }
    }

    /// True when a person allowed removals to go on although a copy is unreachable; false
    /// (the safe side) until then.
    #[must_use]
    pub fn allow_unreachable_override(&self) -> bool {
        self.settings.get(GovernanceKey::AllowUnreachableOverride) == 1
    }

    /// The governance settings in force.
    #[must_use]
    pub fn settings(&self) -> &GovernanceSettings {
        &self.settings
    }

    /// The policy in force.
    #[must_use]
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Every named hold, in order of name and scope.
    pub fn holds(&self) -> impl Iterator<Item = (&HoldKey, &HoldInfo)> {
        self.holds.iter()
    }

    /// The number of named holds.
    #[must_use]
    pub fn hold_count(&self) -> usize {
        self.holds.len()
    }

    /// True when the hold is in force.
    #[must_use]
    pub fn has_hold(&self, key: &HoldKey) -> bool {
        self.holds.contains_key(key)
    }

    /// The names of the holds that stop any removal of the object with `labels`: its own
    /// named holds and every hold whose selector matches it, sorted, each once.
    #[must_use]
    pub fn blocking_holds(&self, record: &ObjectRecord, labels: &Labels) -> Vec<HoldName> {
        let mut names: Vec<HoldName> = record.governance.holds.clone();
        for key in self.holds.keys() {
            if let HoldScope::Selector(selector) = &key.scope {
                if selector.matches(labels) {
                    names.push(key.name.clone());
                }
            }
        }
        names.sort();
        names.dedup();
        names
    }

    /// The canonical bytes, to compare a live book with a rebuilt one.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        self.policy.encode(&mut out);
        self.settings.encode(&mut out);
        out.u64(u64::try_from(self.holds.len()).unwrap_or(u64::MAX));
        for (key, info) in &self.holds {
            key.name.encode(&mut out);
            key.scope.encode(&mut out);
            info.by.encode(&mut out);
            info.reason.encode(&mut out);
            info.at.encode(&mut out);
        }
        out.into_bytes()
    }
}
