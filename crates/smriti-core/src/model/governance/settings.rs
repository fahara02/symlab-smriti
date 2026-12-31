//! Governance settings: every limit and threshold of governance is a named setting with a
//! documented default and a validated range, changed at run time by a journaled decision (who,
//! why, when) that takes effect at the next step and replays to the same state. The ceilings of
//! the encoding (`APPROVERS_MAX`, `RULES_MAX`, ...) are the format's bounds; a setting may only
//! narrow them.

use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::governance::limits::APPROVERS_MAX;
use crate::model::governance::policy::RULES_MAX;

/// The default wait in the holding area: 30 days.
pub const PURGE_WAIT_DEFAULT: u64 = 30 * 86_400_000;
/// The longest wait in the holding area: about ten years.
pub const PURGE_WAIT_MAX: u64 = 3_650 * 86_400_000;

/// Named holds in the book at most: the ceiling of `holds_max`.
pub const HOLDS_CEILING: u64 = 65_536;

/// A governance setting, by its key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GovernanceKey {
    /// Named holds in the book at most; at the limit a new hold is refused.
    HoldsMax,
    /// Approvers named in one removal at most.
    ApproversMax,
    /// Rules of one policy at most.
    RulesMax,
    /// Fresh copies on distinct devices the 3-2-1 picture wants.
    PictureCopiesMin,
    /// Media the 3-2-1 picture wants.
    PictureMediaMin,
    /// Off-site copies the 3-2-1 picture wants.
    PictureOffSiteMin,
    /// 1 to allow removals that go on without unreachable copies, 0 (the default) to refuse.
    AllowUnreachableOverride,
    /// How long an authorized removal waits in the holding area before its purge, in ms.
    PurgeWaitMs,
}

/// A setting's name, default and range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GovernanceBound {
    /// The name, as `smriti config get/set` writes it.
    pub name: &'static str,
    /// The default.
    pub default: u64,
    /// The least value.
    pub min: u64,
    /// The largest value.
    pub max: u64,
}

/// Why a setting's value was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GovernanceSettingProblem {
    /// The value lies outside the setting's range.
    OutOfRange {
        /// The setting.
        key: GovernanceKey,
        /// The value given.
        value: u64,
        /// The least value.
        min: u64,
        /// The largest value.
        max: u64,
    },
}

/// A ceiling of the encoding as a count.
fn ceiling(limit: usize) -> u64 {
    u64::try_from(limit).unwrap_or(u64::MAX)
}

impl GovernanceKey {
    /// Every key, in order.
    pub const ALL: [GovernanceKey; 8] = [
        GovernanceKey::HoldsMax,
        GovernanceKey::ApproversMax,
        GovernanceKey::RulesMax,
        GovernanceKey::PictureCopiesMin,
        GovernanceKey::PictureMediaMin,
        GovernanceKey::PictureOffSiteMin,
        GovernanceKey::AllowUnreachableOverride,
        GovernanceKey::PurgeWaitMs,
    ];

    /// The setting's name, default and range.
    #[must_use]
    pub fn bound(self) -> GovernanceBound {
        let (name, default, min, max) = match self {
            GovernanceKey::HoldsMax => ("governance.holds_max", 4_096, 1, HOLDS_CEILING),
            GovernanceKey::ApproversMax => {
                ("governance.approvers_max", 16, 1, ceiling(APPROVERS_MAX))
            }
            GovernanceKey::RulesMax => ("governance.rules_max", 64, 1, ceiling(RULES_MAX)),
            GovernanceKey::PictureCopiesMin => ("governance.picture_copies_min", 3, 1, 16),
            GovernanceKey::PictureMediaMin => ("governance.picture_media_min", 2, 1, 8),
            GovernanceKey::PictureOffSiteMin => ("governance.picture_off_site_min", 1, 0, 16),
            GovernanceKey::AllowUnreachableOverride => {
                ("governance.allow_unreachable_override", 0, 0, 1)
            }
            GovernanceKey::PurgeWaitMs => (
                "governance.purge_wait_ms",
                PURGE_WAIT_DEFAULT,
                0,
                PURGE_WAIT_MAX,
            ),
        };
        GovernanceBound {
            name,
            default,
            min,
            max,
        }
    }

    /// The key with this name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<GovernanceKey> {
        GovernanceKey::ALL
            .into_iter()
            .find(|key| key.bound().name == name)
    }

    /// Checks a value against the range.
    ///
    /// # Errors
    /// `OutOfRange`.
    pub fn check(self, value: u64) -> Result<(), GovernanceSettingProblem> {
        let bound = self.bound();
        if value < bound.min || value > bound.max {
            return Err(GovernanceSettingProblem::OutOfRange {
                key: self,
                value,
                min: bound.min,
                max: bound.max,
            });
        }
        Ok(())
    }

    /// The tag of the key in the journal.
    const fn tag(self) -> u8 {
        match self {
            GovernanceKey::HoldsMax => 0,
            GovernanceKey::ApproversMax => 1,
            GovernanceKey::RulesMax => 2,
            GovernanceKey::PictureCopiesMin => 3,
            GovernanceKey::PictureMediaMin => 4,
            GovernanceKey::PictureOffSiteMin => 5,
            GovernanceKey::AllowUnreachableOverride => 6,
            GovernanceKey::PurgeWaitMs => 7,
        }
    }
}

/// The values of every governance setting.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GovernanceSettings {
    values: [u64; 8],
}

impl Default for GovernanceSettings {
    fn default() -> GovernanceSettings {
        GovernanceSettings {
            values: GovernanceKey::ALL.map(|key| key.bound().default),
        }
    }
}

impl GovernanceSettings {
    /// The value of `key`.
    #[must_use]
    pub fn get(&self, key: GovernanceKey) -> u64 {
        let position = usize::from(key.tag());
        self.values
            .get(position)
            .copied()
            .unwrap_or(key.bound().default)
    }

    /// Sets `key` to `value`, if it lies in its range; otherwise nothing changes.
    ///
    /// # Errors
    /// `OutOfRange`.
    pub fn set(&mut self, key: GovernanceKey, value: u64) -> Result<(), GovernanceSettingProblem> {
        key.check(value)?;
        let position = usize::from(key.tag());
        if let Some(slot) = self.values.get_mut(position) {
            *slot = value;
        }
        Ok(())
    }

    /// Every setting with its value, in key order.
    pub fn all(&self) -> impl Iterator<Item = (GovernanceKey, u64)> + '_ {
        GovernanceKey::ALL
            .into_iter()
            .map(|key| (key, self.get(key)))
    }
}

impl Encode for GovernanceKey {
    fn encode(&self, out: &mut Encoder) {
        out.tag(self.tag());
    }
}

impl Decode for GovernanceKey {
    fn decode(input: &mut Decoder<'_>) -> Result<GovernanceKey, DecodeError> {
        let at = input.position();
        let found = input.tag()?;
        GovernanceKey::ALL
            .into_iter()
            .find(|key| key.tag() == found)
            .ok_or(DecodeError::BadTag { at })
    }
}

impl Encode for GovernanceSettings {
    fn encode(&self, out: &mut Encoder) {
        for (_, value) in self.all() {
            out.u64(value);
        }
    }
}
