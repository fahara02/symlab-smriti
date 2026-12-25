//! How an external store's copies are checked: by a digest header the store sends with `HEAD`
//! (cheap), or by a full `GET` hashed here (sure), on a schedule measured on the checker's
//! monotonic clock.

use std::time::Duration;

use crate::ids::Mono;

/// How one check is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckMode {
    /// `HEAD`, and compare the digest header with the expected SHA-256.
    DigestHeader,
    /// `GET` the whole object and hash it here.
    FullGet,
}

/// What a check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalCheck {
    /// The store has the object with the expected SHA-256.
    Matches(CheckedBy),
    /// The store has an object under the key with another SHA-256.
    Differs(CheckedBy),
    /// The store answered that it has no object under the key.
    Missing,
    /// A digest-header check found no usable digest header; nothing is known.
    NoDigestHeader,
}

/// What a check's answer rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedBy {
    /// The digest header the store sent.
    DigestHeader,
    /// The bytes, hashed here.
    FullHash,
}

/// Where the store puts an object's SHA-256 in its answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DigestHeader {
    /// Nowhere: only full checks are possible.
    None,
    /// A header with the SHA-256 in hexadecimal, named here (for example `x-content-sha256`).
    HexSha256(String),
    /// `Repr-Digest: sha-256=:<base64>:` (RFC 9530).
    ReprDigest,
}

/// When an object at an external store is checked next, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckSchedule {
    /// The time between two checks of one object.
    pub every: Duration,
    /// Every this many checks, the check is a full `GET`; the others use the digest header.
    /// 1 makes every check full; 0 is taken as 1.
    pub full_every: u32,
}

impl CheckSchedule {
    /// Whether an object last checked at `last` (never, if `None`) is due at `now`.
    pub fn due(&self, last: Option<Mono>, now: Mono) -> bool {
        last.is_none_or(|checked| now >= checked.plus(self.every))
    }

    /// How the check numbered `number` (from 0) of one object is made. The first check is
    /// always full: a digest header is trusted only after the bytes once agreed with it.
    pub fn mode(&self, number: u64) -> CheckMode {
        let period = u64::from(self.full_every.max(1));
        if number.checked_rem(period) == Some(0) {
            CheckMode::FullGet
        } else {
            CheckMode::DigestHeader
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-EXT-005
    #[test]
    fn the_schedule_is_deterministic() {
        let schedule = CheckSchedule {
            every: Duration::from_secs(10),
            full_every: 3,
        };
        assert!(schedule.due(None, Mono(0)));
        assert!(!schedule.due(Some(Mono(5)), Mono(5).plus(Duration::from_secs(9))));
        assert!(schedule.due(Some(Mono(5)), Mono(5).plus(Duration::from_secs(10))));
        let modes: Vec<CheckMode> = (0..6).map(|number| schedule.mode(number)).collect();
        assert_eq!(
            modes,
            [
                CheckMode::FullGet,
                CheckMode::DigestHeader,
                CheckMode::DigestHeader,
                CheckMode::FullGet,
                CheckMode::DigestHeader,
                CheckMode::DigestHeader
            ]
        );
        let zero = CheckSchedule {
            every: Duration::ZERO,
            full_every: 0,
        };
        assert_eq!(zero.mode(7), CheckMode::FullGet);
    }
}
