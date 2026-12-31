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

/// A key destroyed so that no copy left behind can be opened again (crypto-shredding), as the
/// host's key ledger recorded it. Only the key's id and the moment: never the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum DestroyedKey {
    /// The object's own data key.
    DataKey {
        /// The data key's id, as written in the sealed copies.
        id: [u8; 16],
        /// When it was destroyed.
        at: CalendarMs,
    },
    /// The key-encryption key of the object's tenant, which wrapped its data key.
    TenantKey {
        /// The KEK's id.
        id: [u8; 8],
        /// When it was destroyed.
        at: CalendarMs,
    },
    /// A wrapped copy of the destroyed data key `id` left on the key shelf of a place that
    /// could not be reached when the key was destroyed.
    KeyCopyLeft {
        /// The data key's id.
        id: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// The copy of the destroyed data key left at `place` was taken off its shelf when the
    /// place came back, before it served any read.
    KeyCopyRemoved {
        /// The data key's id.
        id: [u8; 16],
        /// The place.
        place: PlaceId,
        /// When.
        at: CalendarMs,
    },
    /// A place no longer configured once held a shelf: a wrapped copy of the destroyed data key
    /// may be left there.
    KeyCopyMayBeLeft {
        /// The data key's id.
        id: [u8; 16],
        /// The place.
        place: PlaceId,
    },
    /// A place no longer configured once held a sealed copy of the object: the copy may be left
    /// there, with its key destroyed.
    CopyMayBeLeft {
        /// The place.
        place: PlaceId,
    },
    /// The home's record of the places that held shelves or copies began after this data key
    /// was made: what the certificate says of copies left covers the configured places only.
    ConfiguredPlacesOnly,
}

/// The record of a finished removal: everything a later reader needs to know what was removed,
/// from where, by whose approval and when, and where the journal stood.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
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
    /// Keys destroyed before it was issued, sorted: every copy left (see `left`) is then left
    /// with its keys destroyed; and the places whose key shelf kept a copy of a destroyed data
    /// key (`KeyCopyLeft`). The core leaves it empty; the host fills it from its ledger.
    pub keys_destroyed: Vec<DestroyedKey>,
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

impl Encode for DestroyedKey {
    fn encode(&self, out: &mut Encoder) {
        match self {
            DestroyedKey::DataKey { id, at } => {
                out.tag(0);
                out.fixed(id);
                at.encode(out);
            }
            DestroyedKey::TenantKey { id, at } => {
                out.tag(1);
                out.fixed(id);
                at.encode(out);
            }
            DestroyedKey::KeyCopyLeft { id, place } => {
                out.tag(2);
                out.fixed(id);
                place.encode(out);
            }
            DestroyedKey::KeyCopyRemoved { id, place, at } => {
                out.tag(3);
                out.fixed(id);
                place.encode(out);
                at.encode(out);
            }
            DestroyedKey::KeyCopyMayBeLeft { id, place } => {
                out.tag(4);
                out.fixed(id);
                place.encode(out);
            }
            DestroyedKey::CopyMayBeLeft { place } => {
                out.tag(5);
                place.encode(out);
            }
            DestroyedKey::ConfiguredPlacesOnly => out.tag(6),
        }
    }
}

impl Decode for DestroyedKey {
    fn decode(input: &mut Decoder<'_>) -> Result<DestroyedKey, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(DestroyedKey::DataKey {
                id: input.fixed()?,
                at: CalendarMs::decode(input)?,
            }),
            1 => Ok(DestroyedKey::TenantKey {
                id: input.fixed()?,
                at: CalendarMs::decode(input)?,
            }),
            2 => Ok(DestroyedKey::KeyCopyLeft {
                id: input.fixed()?,
                place: PlaceId::decode(input)?,
            }),
            3 => Ok(DestroyedKey::KeyCopyRemoved {
                id: input.fixed()?,
                place: PlaceId::decode(input)?,
                at: CalendarMs::decode(input)?,
            }),
            4 => Ok(DestroyedKey::KeyCopyMayBeLeft {
                id: input.fixed()?,
                place: PlaceId::decode(input)?,
            }),
            5 => Ok(DestroyedKey::CopyMayBeLeft {
                place: PlaceId::decode(input)?,
            }),
            6 => Ok(DestroyedKey::ConfiguredPlacesOnly),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

/// The journal head and the destroyed keys, after one tag: 0 none, 1 a head, 2 keys only, 3 a
/// head then keys. A certificate without destroyed keys has the bytes it had before they
/// existed (tags 0 and 1), so its signature still holds.
fn encode_tail(body: &CertificateBody, out: &mut Encoder) {
    let keys = !body.keys_destroyed.is_empty();
    let tag = match (&body.journal_head, keys) {
        (None, false) => 0,
        (Some(_), false) => 1,
        (None, true) => 2,
        (Some(_), true) => 3,
    };
    out.tag(tag);
    if let Some(head) = &body.journal_head {
        head.encode(out);
    }
    if keys {
        out.list(&body.keys_destroyed);
    }
}

/// The journal head and the destroyed keys written by `encode_tail`.
fn decode_tail(input: &mut Decoder<'_>) -> Result<(Option<Link>, Vec<DestroyedKey>), DecodeError> {
    let at = input.position();
    let (head, keys) = match input.tag()? {
        0 => (false, false),
        1 => (true, false),
        2 => (false, true),
        3 => (true, true),
        _ => return Err(DecodeError::BadTag { at }),
    };
    let journal_head = if head {
        Some(Link::decode(input)?)
    } else {
        None
    };
    let keys_destroyed = if keys {
        let list = input.ordered_list(|key: &DestroyedKey| *key)?;
        if list.is_empty() {
            return Err(DecodeError::NotCanonical { at });
        }
        list
    } else {
        Vec::new()
    };
    Ok((journal_head, keys_destroyed))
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
        encode_tail(self, out);
    }
}

impl Decode for CertificateBody {
    fn decode(input: &mut Decoder<'_>) -> Result<CertificateBody, DecodeError> {
        let object = ObjectId::decode(input)?;
        let size = ByteCount::decode(input)?;
        let cause = RemovalCause::decode(input)?;
        let removed_from = input.ordered_list(|place: &PlaceId| *place)?;
        let left = input.ordered_list(|left: &LeftCopy| left.place)?;
        let bytes_freed = ByteCount::decode(input)?;
        let approvers = input.ordered_list(|person: &PersonId| person.clone())?;
        let unreachable_override = input.option()?;
        let authorized_at = CalendarMs::decode(input)?;
        let purge_started_at = CalendarMs::decode(input)?;
        let issued_at = CalendarMs::decode(input)?;
        let (journal_head, keys_destroyed) = decode_tail(input)?;
        Ok(CertificateBody {
            object,
            size,
            cause,
            removed_from,
            left,
            bytes_freed,
            approvers,
            unreachable_override,
            authorized_at,
            purge_started_at,
            issued_at,
            journal_head,
            keys_destroyed,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn body(keys_destroyed: Vec<DestroyedKey>) -> CertificateBody {
        CertificateBody {
            object: ObjectId([1; 32]),
            size: ByteCount(10),
            cause: RemovalCause::EndOfRetention,
            removed_from: vec![PlaceId([2; 16])],
            left: vec![LeftCopy {
                place: PlaceId([3; 16]),
                reason: LeftReason::Unreachable,
            }],
            bytes_freed: ByteCount(10),
            approvers: Vec::new(),
            unreachable_override: None,
            authorized_at: CalendarMs(5),
            purge_started_at: CalendarMs(6),
            issued_at: CalendarMs(7),
            journal_head: None,
            keys_destroyed,
        }
    }

    fn round_trip(body: &CertificateBody) -> CertificateBody {
        let mut out = Encoder::new();
        body.encode(&mut out);
        let bytes = out.into_bytes();
        let mut input = Decoder::new(&bytes);
        input.version().unwrap();
        let back = CertificateBody::decode(&mut input).unwrap();
        input.finish().unwrap();
        back
    }

    // covers: REQ-ENGINE-024
    #[test]
    fn destroyed_keys_read_back_and_a_certificate_without_them_keeps_its_bytes() {
        let plain = body(Vec::new());
        let bytes = plain.signing_bytes();
        // Before destroyed keys existed the tail was an option: tag 0, nothing after.
        assert_eq!(bytes.last(), Some(&0));
        assert_eq!(round_trip(&plain), plain);
        let keys = vec![
            DestroyedKey::DataKey {
                id: [4; 16],
                at: CalendarMs(8),
            },
            DestroyedKey::TenantKey {
                id: [5; 8],
                at: CalendarMs(9),
            },
            DestroyedKey::KeyCopyLeft {
                id: [4; 16],
                place: PlaceId([3; 16]),
            },
            DestroyedKey::KeyCopyRemoved {
                id: [4; 16],
                place: PlaceId([3; 16]),
                at: CalendarMs(10),
            },
            DestroyedKey::KeyCopyMayBeLeft {
                id: [4; 16],
                place: PlaceId([5; 16]),
            },
            DestroyedKey::CopyMayBeLeft {
                place: PlaceId([5; 16]),
            },
            DestroyedKey::ConfiguredPlacesOnly,
        ];
        let shredded = body(keys);
        assert_eq!(round_trip(&shredded), shredded);
        assert_ne!(shredded.signing_bytes(), bytes);
    }
}
