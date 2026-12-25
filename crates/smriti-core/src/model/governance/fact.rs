//! Governance facts: what the journal records of placement policy, holds, retention, removal
//! authorizations and certificates. They travel inside `Fact::Governance`, under one tag of the
//! journal, with sub-tags of their own that never change meaning.

use crate::base::ids::ObjectId;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::governance::certificate::{RemovalAuthorization, SignedCertificate};
use crate::model::governance::policy::Policy;
use crate::model::governance::selector::LabelSelector;
use crate::model::governance::words::{CalendarMs, HoldName, PersonId, Reason};

/// What a hold covers: one object, or every object a selector matches.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HoldScope {
    /// One object.
    Object(ObjectId),
    /// Every object whose labels match, now and later.
    Selector(LabelSelector),
}

/// Who set a retention end.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RetentionSource {
    /// A person, by command.
    Person(PersonId),
    /// The policy's rule with this position, when the policy was applied.
    Rule(u32),
}

/// One governance fact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GovernanceFact {
    /// A person set the whole policy, replacing the one before.
    PolicySet {
        /// The policy.
        policy: Policy,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// A person allowed, or forbade, removals that go on although a copy is unreachable. It
    /// starts forbidden.
    OverrideSetting {
        /// True to allow.
        allowed: bool,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
    },
    /// A person set a named hold.
    HoldSet {
        /// Its name.
        name: HoldName,
        /// What it covers.
        scope: HoldScope,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
        /// When.
        at: CalendarMs,
    },
    /// A person released a named hold.
    HoldReleased {
        /// Its name.
        name: HoldName,
        /// What it covered.
        scope: HoldScope,
        /// Who.
        by: PersonId,
        /// Why.
        reason: Reason,
        /// When.
        at: CalendarMs,
    },
    /// The retention of an object ends at `until`.
    RetentionSet {
        /// The object.
        object: ObjectId,
        /// When its retention ends.
        until: CalendarMs,
        /// Who set it.
        source: RetentionSource,
    },
    /// A removal passed every check and was authorized.
    RemovalAuthorized {
        /// The object.
        object: ObjectId,
        /// The authorization.
        authorization: RemovalAuthorization,
    },
    /// A finished removal's signed certificate. Kept forever.
    CertificateIssued {
        /// The certificate.
        certificate: SignedCertificate,
    },
}

impl GovernanceFact {
    /// The object the fact is about; none for the policy and selector holds.
    #[must_use]
    pub fn object(&self) -> Option<ObjectId> {
        match self {
            GovernanceFact::PolicySet { .. } | GovernanceFact::OverrideSetting { .. } => None,
            GovernanceFact::HoldSet { scope, .. } | GovernanceFact::HoldReleased { scope, .. } => {
                match scope {
                    HoldScope::Object(object) => Some(*object),
                    HoldScope::Selector(_) => None,
                }
            }
            GovernanceFact::RetentionSet { object, .. }
            | GovernanceFact::RemovalAuthorized { object, .. } => Some(*object),
            GovernanceFact::CertificateIssued { certificate } => Some(certificate.body.object),
        }
    }
}

impl Encode for HoldScope {
    fn encode(&self, out: &mut Encoder) {
        match self {
            HoldScope::Object(object) => {
                out.tag(0);
                object.encode(out);
            }
            HoldScope::Selector(selector) => {
                out.tag(1);
                selector.encode(out);
            }
        }
    }
}

impl Decode for HoldScope {
    fn decode(input: &mut Decoder<'_>) -> Result<HoldScope, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => ObjectId::decode(input).map(HoldScope::Object),
            1 => LabelSelector::decode(input).map(HoldScope::Selector),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

impl Encode for RetentionSource {
    fn encode(&self, out: &mut Encoder) {
        match self {
            RetentionSource::Person(person) => {
                out.tag(0);
                person.encode(out);
            }
            RetentionSource::Rule(rule) => {
                out.tag(1);
                out.u64(u64::from(*rule));
            }
        }
    }
}

impl Decode for RetentionSource {
    fn decode(input: &mut Decoder<'_>) -> Result<RetentionSource, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => PersonId::decode(input).map(RetentionSource::Person),
            1 => input.narrow().map(RetentionSource::Rule),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

/// Sub-tags of the governance facts. A sub-tag never changes meaning.
mod tag {
    pub const POLICY: u8 = 0;
    pub const OVERRIDE: u8 = 1;
    pub const HOLD_SET: u8 = 2;
    pub const HOLD_RELEASED: u8 = 3;
    pub const RETENTION: u8 = 4;
    pub const AUTHORIZED: u8 = 5;
    pub const CERTIFICATE: u8 = 6;
}

/// Writes the fields of a hold fact.
fn encode_hold(out: &mut Encoder, (name, scope): (&HoldName, &HoldScope), by: &PersonId) {
    name.encode(out);
    scope.encode(out);
    by.encode(out);
}

impl Encode for GovernanceFact {
    fn encode(&self, out: &mut Encoder) {
        match self {
            GovernanceFact::PolicySet { policy, by, reason } => {
                out.tag(tag::POLICY);
                policy.encode(out);
                by.encode(out);
                reason.encode(out);
            }
            GovernanceFact::OverrideSetting {
                allowed,
                by,
                reason,
            } => {
                out.tag(tag::OVERRIDE);
                out.bool(*allowed);
                by.encode(out);
                reason.encode(out);
            }
            GovernanceFact::HoldSet { .. } | GovernanceFact::HoldReleased { .. } => {
                encode_hold_fact(self, out);
            }
            GovernanceFact::RetentionSet { .. }
            | GovernanceFact::RemovalAuthorized { .. }
            | GovernanceFact::CertificateIssued { .. } => encode_object_fact(self, out),
        }
    }
}

/// Writes a hold set or released.
fn encode_hold_fact(fact: &GovernanceFact, out: &mut Encoder) {
    let (found, name, scope, by, reason, at) = match fact {
        GovernanceFact::HoldSet {
            name,
            scope,
            by,
            reason,
            at,
        } => (tag::HOLD_SET, name, scope, by, reason, at),
        GovernanceFact::HoldReleased {
            name,
            scope,
            by,
            reason,
            at,
        } => (tag::HOLD_RELEASED, name, scope, by, reason, at),
        GovernanceFact::PolicySet { .. }
        | GovernanceFact::OverrideSetting { .. }
        | GovernanceFact::RetentionSet { .. }
        | GovernanceFact::RemovalAuthorized { .. }
        | GovernanceFact::CertificateIssued { .. } => return,
    };
    out.tag(found);
    encode_hold(out, (name, scope), by);
    reason.encode(out);
    at.encode(out);
}

/// Writes a fact about one object's retention or removal.
fn encode_object_fact(fact: &GovernanceFact, out: &mut Encoder) {
    match fact {
        GovernanceFact::RetentionSet {
            object,
            until,
            source,
        } => {
            out.tag(tag::RETENTION);
            object.encode(out);
            until.encode(out);
            source.encode(out);
        }
        GovernanceFact::RemovalAuthorized {
            object,
            authorization,
        } => {
            out.tag(tag::AUTHORIZED);
            object.encode(out);
            authorization.encode(out);
        }
        GovernanceFact::CertificateIssued { certificate } => {
            out.tag(tag::CERTIFICATE);
            certificate.encode(out);
        }
        GovernanceFact::PolicySet { .. }
        | GovernanceFact::OverrideSetting { .. }
        | GovernanceFact::HoldSet { .. }
        | GovernanceFact::HoldReleased { .. } => {}
    }
}

impl Decode for GovernanceFact {
    fn decode(input: &mut Decoder<'_>) -> Result<GovernanceFact, DecodeError> {
        let at = input.position();
        match input.tag()? {
            tag::POLICY => Ok(GovernanceFact::PolicySet {
                policy: Policy::decode(input)?,
                by: PersonId::decode(input)?,
                reason: Reason::decode(input)?,
            }),
            tag::OVERRIDE => Ok(GovernanceFact::OverrideSetting {
                allowed: input.bool()?,
                by: PersonId::decode(input)?,
                reason: Reason::decode(input)?,
            }),
            found @ (tag::HOLD_SET | tag::HOLD_RELEASED) => decode_hold(found, input),
            tag::RETENTION => Ok(GovernanceFact::RetentionSet {
                object: ObjectId::decode(input)?,
                until: CalendarMs::decode(input)?,
                source: RetentionSource::decode(input)?,
            }),
            tag::AUTHORIZED => Ok(GovernanceFact::RemovalAuthorized {
                object: ObjectId::decode(input)?,
                authorization: RemovalAuthorization::decode(input)?,
            }),
            tag::CERTIFICATE => Ok(GovernanceFact::CertificateIssued {
                certificate: SignedCertificate::decode(input)?,
            }),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

/// Reads the rest of a hold fact, whose sub-tag was `found`.
fn decode_hold(found: u8, input: &mut Decoder<'_>) -> Result<GovernanceFact, DecodeError> {
    let name = HoldName::decode(input)?;
    let scope = HoldScope::decode(input)?;
    let by = PersonId::decode(input)?;
    let reason = Reason::decode(input)?;
    let at = CalendarMs::decode(input)?;
    if found == tag::HOLD_SET {
        return Ok(GovernanceFact::HoldSet {
            name,
            scope,
            by,
            reason,
            at,
        });
    }
    Ok(GovernanceFact::HoldReleased {
        name,
        scope,
        by,
        reason,
        at,
    })
}
