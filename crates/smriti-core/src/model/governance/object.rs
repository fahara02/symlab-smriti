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
            }
            GovernanceFact::HoldSet { .. }
            | GovernanceFact::HoldReleased { .. }
            | GovernanceFact::PolicySet { .. }
            | GovernanceFact::OverrideSetting { .. } => {}
        }
    }

    /// True while a removal at the end of the object's retention is authorized: its copies are
    /// removed everywhere, without witnesses.
    #[must_use]
    pub fn disposing(&self) -> bool {
        self.authorization
            .as_ref()
            .is_some_and(|authorization| authorization.cause == RemovalCause::EndOfRetention)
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
    }
}

impl Decode for ObjectGovernance {
    fn decode(input: &mut Decoder<'_>) -> Result<ObjectGovernance, DecodeError> {
        Ok(ObjectGovernance {
            holds: input.ordered_list(|name: &HoldName| name.clone())?,
            retention_until: input.option()?,
            authorization: input.option()?,
            certificates: input.list()?,
        })
    }
}
