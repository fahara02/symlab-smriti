//! Journal records: a batch of facts with its number (a logical clock), its writer, a link to
//! the writer's record before it, and its own hash. On disk a record is its canonical bytes
//! followed by its hash, so a torn, cut or edited record is found by reading it alone.

use crate::base::hash::ChainHash;
use crate::base::ids::{PlaceId, RecordHash};
use crate::base::units::{RecordNo, TimeMs};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::defaults::JOURNAL_BATCH_FACTS_MAX;
use crate::model::fact::Fact;

/// The writer's record before this one: its number and hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Link {
    /// Its number.
    pub number: RecordNo,
    /// Its hash.
    pub hash: RecordHash,
}

/// One record of the journal, before it is sealed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalRecord {
    /// The logical clock: one more than the largest number the writer had seen.
    pub number: RecordNo,
    /// The engine that wrote it, by the UUID of its home place.
    pub writer: PlaceId,
    /// The writer's record before this one; none for its first.
    pub previous: Option<Link>,
    /// The writer's moment, for people only: merges never read it.
    pub at: TimeMs,
    /// The facts, in order.
    pub facts: Vec<Fact>,
}

/// A record with its hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedRecord {
    /// The record.
    pub record: JournalRecord,
    /// The hash of the record's canonical bytes.
    pub hash: RecordHash,
}

/// Why bytes are not a sound record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordError {
    /// The bytes are not the canonical form of a record and a hash.
    Unreadable(DecodeError),
    /// The hash does not match the record: it was torn, cut or edited.
    BadSeal,
    /// A sound record, but not the number or writer its round claims.
    WrongClaim,
}

impl SealedRecord {
    /// Seals `record` with the chain hash.
    #[must_use]
    pub fn seal(record: JournalRecord, hasher: &dyn ChainHash) -> SealedRecord {
        let hash = hasher.digest(&body_bytes(&record));
        SealedRecord { record, hash }
    }

    /// The bytes on disk: the record's canonical bytes, then its hash.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        self.record.encode(&mut out);
        self.hash.encode(&mut out);
        out.into_bytes()
    }

    /// Reads a record from its bytes on disk and checks its seal.
    ///
    /// # Errors
    /// `Unreadable` for bytes that are not a record and a hash; `BadSeal` when the hash does
    /// not match.
    pub fn from_bytes(bytes: &[u8], hasher: &dyn ChainHash) -> Result<SealedRecord, RecordError> {
        let mut input = Decoder::new(bytes);
        let read = |input: &mut Decoder<'_>| -> Result<SealedRecord, DecodeError> {
            input.version()?;
            let record = JournalRecord::decode(input)?;
            let hash = RecordHash::decode(input)?;
            input.finish()?;
            Ok(SealedRecord { record, hash })
        };
        let sealed = read(&mut input).map_err(RecordError::Unreadable)?;
        if hasher.digest(&body_bytes(&sealed.record)) != sealed.hash {
            return Err(RecordError::BadSeal);
        }
        Ok(sealed)
    }

    /// This record as the link of the writer's next one.
    #[must_use]
    pub fn link(&self) -> Link {
        Link {
            number: self.record.number,
            hash: self.hash,
        }
    }
}

/// The bytes the hash covers: the version and the record.
fn body_bytes(record: &JournalRecord) -> Vec<u8> {
    let mut out = Encoder::new();
    record.encode(&mut out);
    out.into_bytes()
}

impl Encode for Link {
    fn encode(&self, out: &mut Encoder) {
        self.number.encode(out);
        self.hash.encode(out);
    }
}

impl Decode for Link {
    fn decode(input: &mut Decoder<'_>) -> Result<Link, DecodeError> {
        Ok(Link {
            number: RecordNo::decode(input)?,
            hash: RecordHash::decode(input)?,
        })
    }
}

impl Encode for JournalRecord {
    fn encode(&self, out: &mut Encoder) {
        self.number.encode(out);
        self.writer.encode(out);
        out.option(self.previous.as_ref());
        self.at.encode(out);
        out.list(&self.facts);
    }
}

impl Decode for JournalRecord {
    fn decode(input: &mut Decoder<'_>) -> Result<JournalRecord, DecodeError> {
        let number = RecordNo::decode(input)?;
        let writer = PlaceId::decode(input)?;
        let previous: Option<Link> = input.option()?;
        let at = TimeMs::decode(input)?;
        let facts_at = input.position();
        let facts: Vec<Fact> = input.list()?;
        let too_many =
            u64::try_from(facts.len()).map_or(true, |count| count > JOURNAL_BATCH_FACTS_MAX.max);
        let previous_after = previous.is_none_or(|link| link.number < number);
        if too_many || number == RecordNo(0) || !previous_after {
            return Err(DecodeError::BadNumber { at: facts_at });
        }
        Ok(JournalRecord {
            number,
            writer,
            previous,
            at,
            facts,
        })
    }
}
