//! The small words of governance: a moment on the calendar, the ids of people, the names of
//! holds, reasons, and the kinds of media a place is on. Every text has its limits, checked when
//! it is made and again when it is read back, so a journal never carries one out of bounds.

use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};

/// A moment on the calendar: milliseconds since 1970-01-01 UTC, as the host says it. The core
/// never reads a clock; retention ends and the times of a certificate are in this unit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarMs(pub u64);

impl CalendarMs {
    /// This moment plus `millis`; the end of time when it would overflow.
    #[must_use]
    pub const fn plus(self, millis: u64) -> CalendarMs {
        CalendarMs(self.0.saturating_add(millis))
    }
}

/// Why a text was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextProblem {
    /// It is empty and may not be.
    Empty,
    /// It is longer than its limit, in bytes.
    TooLong {
        /// The limit.
        max: usize,
    },
    /// It holds a control character.
    ControlCharacter,
}

/// Bytes of a person's id at most.
pub const PERSON_BYTES_MAX: usize = 64;
/// Bytes of a hold's name at most.
pub const HOLD_NAME_BYTES_MAX: usize = 64;
/// Bytes of a reason at most.
pub const REASON_BYTES_MAX: usize = 256;

/// Checks a text against its limits.
fn check_text(text: &str, may_be_empty: bool, max: usize) -> Result<(), TextProblem> {
    if text.is_empty() && !may_be_empty {
        return Err(TextProblem::Empty);
    }
    if text.len() > max {
        return Err(TextProblem::TooLong { max });
    }
    if text.chars().any(char::is_control) {
        return Err(TextProblem::ControlCharacter);
    }
    Ok(())
}

/// Reads a text and checks it as `check_text` does.
fn read_text(
    input: &mut Decoder<'_>,
    may_be_empty: bool,
    max: usize,
) -> Result<String, DecodeError> {
    let at = input.position();
    let text = input.text()?;
    check_text(&text, may_be_empty, max).map_err(|_| DecodeError::BadNumber { at })?;
    Ok(text)
}

/// Declares a checked text type.
macro_rules! checked_text {
    ($(#[$doc:meta])* $name:ident, $empty:expr, $max:expr) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// Makes one from `text`.
            ///
            /// # Errors
            /// When the text is empty (where it may not be), too long, or holds a control
            /// character.
            pub fn new(text: &str) -> Result<$name, TextProblem> {
                check_text(text, $empty, $max)?;
                Ok($name(text.to_owned()))
            }

            /// The text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl Encode for $name {
            fn encode(&self, out: &mut Encoder) {
                out.text(&self.0);
            }
        }

        impl Decode for $name {
            fn decode(input: &mut Decoder<'_>) -> Result<$name, DecodeError> {
                read_text(input, $empty, $max).map($name)
            }
        }
    };
}

checked_text!(
    /// A person, by the id the host gives. The host checks who it is; Smriti keeps the id.
    PersonId,
    false,
    PERSON_BYTES_MAX
);
checked_text!(
    /// The name of a hold, such as `"review-2027"`.
    HoldName,
    false,
    HOLD_NAME_BYTES_MAX
);
checked_text!(
    /// Why a person did something, in their words; may be empty.
    Reason,
    true,
    REASON_BYTES_MAX
);

/// The kind of medium a place is on, as a person declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaKind {
    /// Spinning disks.
    Spinning,
    /// Solid-state storage.
    Solid,
    /// Tape.
    Tape,
    /// Optical discs.
    Optical,
    /// An object-store bucket.
    Bucket,
}

impl MediaKind {
    /// Every kind, in tag order.
    pub const ALL: [MediaKind; 5] = [
        MediaKind::Spinning,
        MediaKind::Solid,
        MediaKind::Tape,
        MediaKind::Optical,
        MediaKind::Bucket,
    ];
}

impl Encode for MediaKind {
    fn encode(&self, out: &mut Encoder) {
        out.tag(match self {
            MediaKind::Spinning => 0,
            MediaKind::Solid => 1,
            MediaKind::Tape => 2,
            MediaKind::Optical => 3,
            MediaKind::Bucket => 4,
        });
    }
}

impl Decode for MediaKind {
    fn decode(input: &mut Decoder<'_>) -> Result<MediaKind, DecodeError> {
        let at = input.position();
        match input.tag()? {
            0 => Ok(MediaKind::Spinning),
            1 => Ok(MediaKind::Solid),
            2 => Ok(MediaKind::Tape),
            3 => Ok(MediaKind::Optical),
            4 => Ok(MediaKind::Bucket),
            _ => Err(DecodeError::BadTag { at }),
        }
    }
}

impl Encode for CalendarMs {
    fn encode(&self, out: &mut Encoder) {
        out.u64(self.0);
    }
}

impl Decode for CalendarMs {
    fn decode(input: &mut Decoder<'_>) -> Result<CalendarMs, DecodeError> {
        input.u64().map(CalendarMs)
    }
}
