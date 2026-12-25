//! Removal authorizations and certificates. An authorization is what a person's removal became
//! once every check passed: the cause, the places to remove, the copies left and why, the
//! distinct approvers and the moment. A certificate is the deterministic record of a finished
//! removal, signed by the host's key; this module gives its bytes, never a signature: the core
//! has no dependency. `signing_bytes` is what is signed and verified.

use crate::base::ids::{ObjectId, PlaceId};
use crate::base::units::ByteCount;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::governance::words::{CalendarMs, PersonId, Reason};
use crate::model::record::Link;

/// What a certificate's signature covers first, so it can never be taken for another record.
pub const CERTIFICATE_DOMAIN: &[u8] = b"smriti removal certificate\x00";

/// Why copies are removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RemovalCause {
    /// The object's retention ended: it is removed everywhere.
    EndOfRetention,
    /// A place is left: the copy there is removed.
    LeavePlace(PlaceId),
}

/// Why a copy was left where it is when its object was removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeftReason {
    /// The place was not reachable and a person decided to go on without it.
    Unreachable,
    /// The place is mostly away: nothing is removed from it automatically (guarantee 5).
    OfflineOnly,
}

/// A copy not removed, and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeftCopy {
    /// The place.
    pub place: PlaceId,
    /// Why.
    pub reason: LeftReason,
}

/// A person's decision to go on although a copy is not reachable.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PersonOverride {
    /// Who decided.
    pub by: PersonId,
    /// Why.
    pub reason: Reason,
}

/// A removal that passed every check, as journaled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovalAuthorization {
    /// Why.
    pub cause: RemovalCause,
    /// The places whose copies are removed, sorted.
    pub places: Vec<PlaceId>,
    /// Copies left, sorted by place.
    pub left: Vec<LeftCopy>,
    /// The distinct approvers, sorted.
    pub approvers: Vec<PersonId>,
    /// A person's decision to go on without unreachable copies, if one was needed.
    pub unreachable_override: Option<PersonOverride>,
    /// When it was authorized.
    pub at: CalendarMs,
    /// The first moment it may be purged: until then the copies wait in the holding area.
    pub purge_not_before: CalendarMs,
}

/// The record of a finished removal: everything a later reader needs to know what was removed,
/// from where, by whose approval and when, and where the journal stood.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertificateBody {
    /// The object.
    pub object: ObjectId,
    /// Its size.
    pub size: ByteCount,
    /// Why it was removed.
    pub cause: RemovalCause,
    /// The places whose copies were removed, sorted.
    pub removed_from: Vec<PlaceId>,
    /// Copies left, and why.
    pub left: Vec<LeftCopy>,
    /// Bytes freed: the size times the copies removed.
    pub bytes_freed: ByteCount,
    /// The distinct approvers, sorted.
    pub approvers: Vec<PersonId>,
    /// A person's decision to go on without unreachable copies.
    pub unreachable_override: Option<PersonOverride>,
    /// When the removal was authorized (approved).
    pub authorized_at: CalendarMs,
    /// When its purge began, after the holding area.
    pub purge_started_at: CalendarMs,
    /// When the certificate was made.
    pub issued_at: CalendarMs,
    /// The journal's head when it was made.
    pub journal_head: Option<Link>,
}

/// A certificate with its ed25519 public key and signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedCertificate {
    /// The record.
    pub body: CertificateBody,
    /// The ed25519 public key of the signer.
    pub public_key: [u8; 32],
    /// The ed25519 signature over `body.signing_bytes()`.
    pub signature: [u8; 64],
}

impl CertificateBody {
    /// The bytes the signature covers: the encoding's version, the domain, the body.
    #[must_use]
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        out.fixed(CERTIFICATE_DOMAIN);
        self.encode(&mut out);
        out.into_bytes()
    }
}

impl SignedCertificate {
    /// The certificate's canonical bytes (the encoding's version first), for a file or a screen.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        self.encode(&mut out);
        out.into_bytes()
    }

    /// Reads a certificate from its canonical bytes. The signature is not checked here.
    ///
    /// # Errors
    /// When the bytes are not a certificate's canonical form.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignedCertificate, DecodeError> {
        let mut input = Decoder::new(bytes);
        input.version()?;
        let certificate = SignedCertificate::decode(&mut input)?;
        input.finish()?;
        Ok(certificate)
    }
}

impl Encode for RemovalCause {
    fn encode(&self, out: &mut Encoder) {
        match self {
            RemovalCause::EndOfRetention => out.tag(0),
            RemovalCause::LeavePlace(place) => {
                out.tag(1);
                place.encode(out);
            }
        }
    }
}

impl Decode for RemovalCause {
    fn decode(input: &mut Decoder<'_>) -> Result<RemovalCause, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(RemovalCause::EndOfRetention),
            1 => PlaceId::decode(input).map(RemovalCause::LeavePlace),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

impl Encode for LeftCopy {
    fn encode(&self, out: &mut Encoder) {
        self.place.encode(out);
        out.tag(match self.reason {
            LeftReason::Unreachable => 0,
            LeftReason::OfflineOnly => 1,
        });
    }
}

impl Decode for LeftCopy {
    fn decode(input: &mut Decoder<'_>) -> Result<LeftCopy, DecodeError> {
        let place = PlaceId::decode(input)?;
        let at = input.position();
        let reason = match input.tag()? {
            0 => LeftReason::Unreachable,
            1 => LeftReason::OfflineOnly,
            _ => return Err(DecodeError::BadTag { at }),
        };
        Ok(LeftCopy { place, reason })
    }
}

impl Encode for PersonOverride {
    fn encode(&self, out: &mut Encoder) {
        self.by.encode(out);
        self.reason.encode(out);
    }
}

impl Decode for PersonOverride {
    fn decode(input: &mut Decoder<'_>) -> Result<PersonOverride, DecodeError> {
        Ok(PersonOverride {
            by: PersonId::decode(input)?,
            reason: Reason::decode(input)?,
        })
    }
}

impl Encode for RemovalAuthorization {
    fn encode(&self, out: &mut Encoder) {
        self.cause.encode(out);
        out.list(&self.places);
        out.list(&self.left);
        out.list(&self.approvers);
        out.option(self.unreachable_override.as_ref());
        self.at.encode(out);
        self.purge_not_before.encode(out);
    }
}

impl Decode for RemovalAuthorization {
    fn decode(input: &mut Decoder<'_>) -> Result<RemovalAuthorization, DecodeError> {
        Ok(RemovalAuthorization {
            cause: RemovalCause::decode(input)?,
            places: input.ordered_list(|place: &PlaceId| *place)?,
            left: input.ordered_list(|left: &LeftCopy| left.place)?,
            approvers: input.ordered_list(|person: &PersonId| person.clone())?,
            unreachable_override: input.option()?,
            at: CalendarMs::decode(input)?,
            purge_not_before: CalendarMs::decode(input)?,
        })
    }
}

impl Encode for CertificateBody {
    fn encode(&self, out: &mut Encoder) {
        self.object.encode(out);
        self.size.encode(out);
        self.cause.encode(out);
        out.list(&self.removed_from);
        out.list(&self.left);
        self.bytes_freed.encode(out);
        out.list(&self.approvers);
        out.option(self.unreachable_override.as_ref());
        self.authorized_at.encode(out);
        self.purge_started_at.encode(out);
        self.issued_at.encode(out);
        out.option(self.journal_head.as_ref());
    }
}

impl Decode for CertificateBody {
    fn decode(input: &mut Decoder<'_>) -> Result<CertificateBody, DecodeError> {
        Ok(CertificateBody {
            object: ObjectId::decode(input)?,
            size: ByteCount::decode(input)?,
            cause: RemovalCause::decode(input)?,
            removed_from: input.ordered_list(|place: &PlaceId| *place)?,
            left: input.ordered_list(|left: &LeftCopy| left.place)?,
            bytes_freed: ByteCount::decode(input)?,
            approvers: input.ordered_list(|person: &PersonId| person.clone())?,
            unreachable_override: input.option()?,
            authorized_at: CalendarMs::decode(input)?,
            purge_started_at: CalendarMs::decode(input)?,
            issued_at: CalendarMs::decode(input)?,
            journal_head: input.option()?,
        })
    }
}

impl Encode for SignedCertificate {
    fn encode(&self, out: &mut Encoder) {
        self.body.encode(out);
        out.fixed(&self.public_key);
        out.fixed(&self.signature);
    }
}

impl Decode for SignedCertificate {
    fn decode(input: &mut Decoder<'_>) -> Result<SignedCertificate, DecodeError> {
        Ok(SignedCertificate {
            body: CertificateBody::decode(input)?,
            public_key: input.fixed()?,
            signature: input.fixed()?,
        })
    }
}
