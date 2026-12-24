//! The byte form of the base units, ids and plain values.

use crate::base::ids::{DomainId, ObjectId, PlaceId, RecordHash};
use crate::base::units::{
    ByteCount, DurationMs, Epoch, PartsPerBillion, RecordNo, Seq, TimeMs, WishId,
};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};

impl Encode for u64 {
    fn encode(&self, out: &mut Encoder) {
        out.u64(*self);
    }
}

impl Decode for u64 {
    fn decode(input: &mut Decoder<'_>) -> Result<u64, DecodeError> {
        input.u64()
    }
}

impl Encode for u32 {
    fn encode(&self, out: &mut Encoder) {
        out.u64(u64::from(*self));
    }
}

impl Decode for u32 {
    fn decode(input: &mut Decoder<'_>) -> Result<u32, DecodeError> {
        input.narrow()
    }
}

impl Encode for bool {
    fn encode(&self, out: &mut Encoder) {
        out.bool(*self);
    }
}

impl Decode for bool {
    fn decode(input: &mut Decoder<'_>) -> Result<bool, DecodeError> {
        input.bool()
    }
}

impl Encode for String {
    fn encode(&self, out: &mut Encoder) {
        out.text(self);
    }
}

impl Decode for String {
    fn decode(input: &mut Decoder<'_>) -> Result<String, DecodeError> {
        input.text()
    }
}

impl Encode for TimeMs {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for TimeMs {
    fn decode(input: &mut Decoder<'_>) -> Result<TimeMs, DecodeError> {
        input.narrow::<u64>().map(TimeMs)
    }
}

impl Encode for DurationMs {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for DurationMs {
    fn decode(input: &mut Decoder<'_>) -> Result<DurationMs, DecodeError> {
        input.narrow::<u64>().map(DurationMs)
    }
}

impl Encode for Seq {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for Seq {
    fn decode(input: &mut Decoder<'_>) -> Result<Seq, DecodeError> {
        input.narrow::<u64>().map(Seq)
    }
}

impl Encode for Epoch {
    fn encode(&self, out: &mut Encoder) {
        out.u64(u64::from(self.0));
    }
}

impl Decode for Epoch {
    fn decode(input: &mut Decoder<'_>) -> Result<Epoch, DecodeError> {
        input.narrow::<u32>().map(Epoch)
    }
}

impl Encode for RecordNo {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for RecordNo {
    fn decode(input: &mut Decoder<'_>) -> Result<RecordNo, DecodeError> {
        input.narrow::<u64>().map(RecordNo)
    }
}

impl Encode for ByteCount {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for ByteCount {
    fn decode(input: &mut Decoder<'_>) -> Result<ByteCount, DecodeError> {
        input.narrow::<u64>().map(ByteCount)
    }
}

impl Encode for PartsPerBillion {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for PartsPerBillion {
    fn decode(input: &mut Decoder<'_>) -> Result<PartsPerBillion, DecodeError> {
        input.narrow::<u64>().map(PartsPerBillion)
    }
}

impl Encode for DomainId {
    fn encode(&self, out: &mut Encoder) {
        out.u64(u64::from(self.0));
    }
}

impl Decode for DomainId {
    fn decode(input: &mut Decoder<'_>) -> Result<DomainId, DecodeError> {
        input.narrow::<u32>().map(DomainId)
    }
}

impl Encode for ObjectId {
    fn encode(&self, out: &mut Encoder) {
        out.fixed(&self.0);
    }
}

impl Decode for ObjectId {
    fn decode(input: &mut Decoder<'_>) -> Result<ObjectId, DecodeError> {
        input.fixed::<32>().map(ObjectId)
    }
}

impl Encode for RecordHash {
    fn encode(&self, out: &mut Encoder) {
        out.fixed(&self.0);
    }
}

impl Decode for RecordHash {
    fn decode(input: &mut Decoder<'_>) -> Result<RecordHash, DecodeError> {
        input.fixed::<32>().map(RecordHash)
    }
}

impl Encode for PlaceId {
    fn encode(&self, out: &mut Encoder) {
        out.fixed(&self.0);
    }
}

impl Decode for PlaceId {
    fn decode(input: &mut Decoder<'_>) -> Result<PlaceId, DecodeError> {
        input.fixed::<16>().map(PlaceId)
    }
}

impl Encode for WishId {
    fn encode(&self, out: &mut Encoder) {
        self.epoch.encode(out);
        out.u64(self.number);
    }
}

impl Decode for WishId {
    fn decode(input: &mut Decoder<'_>) -> Result<WishId, DecodeError> {
        let epoch = Epoch::decode(input)?;
        let number = input.u64()?;
        Ok(WishId { epoch, number })
    }
}
