//! What the index holds of one object's governance: its named holds, its retention end, the
//! removal authorized and not yet certified, and its certificates. It is part of the object's
//! record, folded from the object's governance facts, so the files alone rebuild it
//! (guarantee 6).

use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::governance::certificate::{
    RemovalAuthorization, RemovalCause, SignedCertificate,
};
use crate::model::governance::fact::{GovernanceFact, HoldScope};
use crate::model::governance::words::{CalendarMs, HoldName};

/// One object's governance.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectGovernance {
    /// Named holds on this object alone, sorted. Holds by selector are in the book.
    pub holds: Vec<HoldName>,
    /// When its retention ends, if one was set.
    pub retention_until: Option<CalendarMs>,
    /// The removal authorized and not yet certified.
    pub authorization: Option<RemovalAuthorization>,
    /// Certificates of finished removals, in the order issued.
    pub certificates: Vec<SignedCertificate>,
    /// When the purge of the authorized removal began, after the holding area.
    pub purge_started: Option<CalendarMs>,
}

/// How a view sees an object's copies: kept, waiting in the holding area, being purged, or
/// removed. A view shows a copy only while it is `Kept`; nothing else is ever served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewState {
    /// Kept: in every count and view.
    Kept,
    /// Its removal is authorized and waits in the holding area until `until`; still on disk,
    /// out of every count and view, and may be cancelled.
    HeldForPurge {
        /// The first moment of the purge.
        until: CalendarMs,
    },
    /// The purge began; out of every count and view.
    Purging,
    /// Removed by a recorded decision.
    Removed,
}

impl ObjectGovernance {
    /// Changes it by one fact about its object.
    pub fn apply(&mut self, fact: &GovernanceFact) {
        match fact {
            GovernanceFact::HoldSet {
                name,
                scope: HoldScope::Object(_),
                ..
            } => {
                if let Err(at) = self.holds.binary_search(name) {
                    self.holds.insert(at, name.clone());
                }
            }
            GovernanceFact::HoldReleased {
                name,
                scope: HoldScope::Object(_),
                ..
            } => self.holds.retain(|held| held != name),
            GovernanceFact::RetentionSet { until, .. } => self.retention_until = Some(*until),
            GovernanceFact::RemovalAuthorized { authorization, .. } => {
                self.authorization = Some(authorization.clone());
            }
            GovernanceFact::CertificateIssued { certificate } => {
                self.certificates.push(certificate.clone());
                self.authorization = None;
                self.purge_started = None;
            }
            GovernanceFact::RemovalCancelled { .. } => {
                self.authorization = None;
                self.purge_started = None;
            }
            GovernanceFact::PurgeStarted { at, .. } => self.purge_started = Some(*at),
            GovernanceFact::HoldSet { .. }
            | GovernanceFact::HoldReleased { .. }
            | GovernanceFact::PolicySet { .. }
            | GovernanceFact::OverrideSetting { .. }
            | GovernanceFact::SettingSet { .. } => {}
        }
    }

    /// True while a removal at the end of the object's retention is authorized: its copies are
    /// removed everywhere, without witnesses.
    #[must_use]
    pub fn disposing(&self) -> bool {
        self.purge_started.is_some()
            && self
                .authorization
                .as_ref()
                .is_some_and(|authorization| authorization.cause == RemovalCause::EndOfRetention)
    }

    /// True when the copy at `place` is withheld from every count and view: its removal is
    /// authorized (waiting in the holding area, or being purged).
    #[must_use]
    pub fn withheld(&self, place: crate::base::ids::PlaceId) -> bool {
        self.authorization
            .as_ref()
            .is_some_and(|authorization| authorization.places.contains(&place))
    }

    /// How a view sees the copy at `place`; `removed` says whether it is a tombstone.
    #[must_use]
    pub fn view_state(&self, place: crate::base::ids::PlaceId, removed: bool) -> ViewState {
        if removed {
            return ViewState::Removed;
        }
        match (&self.authorization, self.purge_started) {
            (Some(authorization), None) if authorization.places.contains(&place) => {
                ViewState::HeldForPurge {
                    until: authorization.purge_not_before,
                }
            }
            (Some(authorization), Some(_)) if authorization.places.contains(&place) => {
                ViewState::Purging
            }
            (Some(_) | None, _) => ViewState::Kept,
        }
    }

    /// True when its retention ended at `today`.
    #[must_use]
    pub fn retention_ended(&self, today: CalendarMs) -> bool {
        self.retention_until.is_some_and(|until| until <= today)
    }
}

impl Encode for ObjectGovernance {
    fn encode(&self, out: &mut Encoder) {
        out.list(&self.holds);
        out.option(self.retention_until.as_ref());
        out.option(self.authorization.as_ref());
        out.list(&self.certificates);
        out.option(self.purge_started.as_ref());
    }
}

impl Decode for ObjectGovernance {
    fn decode(input: &mut Decoder<'_>) -> Result<ObjectGovernance, DecodeError> {
        Ok(ObjectGovernance {
            holds: input.ordered_list(|name: &HoldName| name.clone())?,
            retention_until: input.option()?,
            authorization: input.option()?,
            certificates: input.list()?,
            purge_started: input.option()?,
        })
    }
}
