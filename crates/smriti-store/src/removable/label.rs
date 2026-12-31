//! The label of a removable volume: which volume it is, which archive it belongs to, when it was
//! first written, and how long its media is declared to last. Plain text, versioned, with
//! exactly one byte form for each label.

use std::fmt;

use crate::ids::{PlaceId, to_hex};

/// The first line of a label.
pub const LABEL_HEADER: &str = "smriti-volume-label 1";
/// The word written for a media life nobody declared.
const LIFE_UNDECLARED: &str = "undeclared";
/// The longest label read, in bytes.
pub(crate) const LABEL_BYTES_MAX: u64 = 1_024;

/// An archive, known by a UUID given by the person who made it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ArchiveId(pub [u8; 16]);

impl fmt::Display for ArchiveId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&to_hex(&self.0))
    }
}

impl fmt::Debug for ArchiveId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "archive:{self}")
    }
}

impl ArchiveId {
    /// Reads 32 hexadecimal digits, as [`fmt::Display`] writes them.
    pub fn from_hex(text: &str) -> Option<ArchiveId> {
        PlaceId::from_hex(text).map(|id| ArchiveId(id.0))
    }
}

/// What a volume says about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeLabel {
    /// The volume's UUID: the id of the place it is.
    pub volume: PlaceId,
    /// The archive it belongs to.
    pub archive: ArchiveId,
    /// When it was first written, in milliseconds since 1970 by the host's wall clock.
    pub first_written_ms: u64,
    /// How long the media is declared to last, in days, when someone declared it.
    pub media_life_days: Option<u32>,
}

/// Why a label could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LabelProblem {
    /// The first line is not [`LABEL_HEADER`] (another format, or another version).
    Header,
    /// A field is missing, out of order, or not a value of its kind.
    Field(&'static str),
    /// Something follows the last field.
    Trailing,
    /// The label is longer than any label this crate writes.
    TooLong,
}

impl VolumeLabel {
    /// The label's bytes: the header, then one `name value` line per field, in a fixed order.
    pub fn encode(&self) -> Vec<u8> {
        let life = self
            .media_life_days
            .map_or_else(|| LIFE_UNDECLARED.to_owned(), |days| days.to_string());
        format!(
            "{LABEL_HEADER}\nvolume {}\narchive {}\nfirst-written-ms {}\nmedia-life-days {life}\n",
            self.volume, self.archive, self.first_written_ms
        )
        .into_bytes()
    }

    /// Reads a label written by [`VolumeLabel::encode`]; any other bytes are refused.
    pub fn decode(bytes: &[u8]) -> Result<VolumeLabel, LabelProblem> {
        let text = std::str::from_utf8(bytes).map_err(|_text| LabelProblem::Header)?;
        let mut lines = text.split_terminator('\n');
        if lines.next() != Some(LABEL_HEADER) {
            return Err(LabelProblem::Header);
        }
        let volume = field(lines.next(), "volume").and_then(PlaceId::from_hex);
        let volume = volume.ok_or(LabelProblem::Field("volume"))?;
        let archive = field(lines.next(), "archive").and_then(ArchiveId::from_hex);
        let archive = archive.ok_or(LabelProblem::Field("archive"))?;
        let first = field(lines.next(), "first-written-ms").and_then(number);
        let first_written_ms = first.ok_or(LabelProblem::Field("first-written-ms"))?;
        let life = field(lines.next(), "media-life-days").ok_or(LabelProblem::Field("life"))?;
        let media_life_days = media_life(life)?;
        if lines.next().is_some() || !text.ends_with('\n') {
            return Err(LabelProblem::Trailing);
        }
        let label = VolumeLabel {
            volume,
            archive,
            first_written_ms,
            media_life_days,
        };
        // Exactly one byte form per label: anything else read is refused.
        if label.encode() != bytes {
            return Err(LabelProblem::Field("canonical form"));
        }
        Ok(label)
    }
}

/// The value of a `name value` line.
fn field<'line>(line: Option<&'line str>, name: &str) -> Option<&'line str> {
    line?.strip_prefix(name)?.strip_prefix(' ')
}

/// A decimal number of plain digits.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A declared media life, or none.
fn media_life(text: &str) -> Result<Option<u32>, LabelProblem> {
    if text == LIFE_UNDECLARED {
        return Ok(None);
    }
    let days = number(text).and_then(|days| u32::try_from(days).ok());
    days.map(Some).ok_or(LabelProblem::Field("media-life-days"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label() -> VolumeLabel {
        VolumeLabel {
            volume: PlaceId([1; 16]),
            archive: ArchiveId([2; 16]),
            first_written_ms: 1_800_000_000_000,
            media_life_days: Some(3_650),
        }
    }

    // covers: REQ-VOLUME-002
    #[test]
    fn a_label_round_trips_and_has_one_byte_form() {
        let bytes = label().encode();
        assert_eq!(VolumeLabel::decode(&bytes), Ok(label()));
        let undeclared = VolumeLabel {
            media_life_days: None,
            ..label()
        };
        assert_eq!(VolumeLabel::decode(&undeclared.encode()), Ok(undeclared));
        let padded = String::from_utf8(bytes).unwrap().replace(" 3650", " 03650");
        assert!(VolumeLabel::decode(padded.as_bytes()).is_err());
    }

    // covers: REQ-VOLUME-002
    #[test]
    fn other_bytes_are_refused_with_a_reason() {
        assert_eq!(VolumeLabel::decode(b"hello\n"), Err(LabelProblem::Header));
        let mut bytes = label().encode();
        bytes.extend_from_slice(b"more\n");
        assert_eq!(VolumeLabel::decode(&bytes), Err(LabelProblem::Trailing));
        let text = format!("{LABEL_HEADER}\nvolume zz\n");
        assert_eq!(
            VolumeLabel::decode(text.as_bytes()),
            Err(LabelProblem::Field("volume"))
        );
    }
}
