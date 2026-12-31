//! The placement policy: ordered rules, each a selector and a target. A target says how many
//! copies are wanted per domain level and medium, how many offline and off-site, how long to
//! keep (the retention a rule gives), and when to leave a place. A protective rule may not leave
//! a place, and while it matches an object no place is left and nothing is removed from it.
//! Nothing here can weaken guarantee 5: the floor of a removal is applied over every rule.

use crate::base::ids::PlaceId;
use crate::base::units::DurationMs;
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::domain::DomainLevel;
use crate::model::governance::media::MediaKind;
use crate::model::governance::selector::{LabelSelector, SelectorProblem};
use crate::model::governance::words::CalendarMs;

/// Rules of one policy at most.
pub const RULES_MAX: usize = 64;
/// Copy wishes of one target at most.
pub const COPY_WISHES_MAX: usize = 8;

/// Copies wanted on distinct nodes at `level`, on `media` (any medium when none).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CopiesWanted {
    /// The level the copies are counted at.
    pub level: DomainLevel,
    /// The medium, or any.
    pub media: Option<MediaKind>,
    /// How many.
    pub count: u8,
}

/// Leave a place: from `not_before` on, the copy at `place` may be freed, but only while
/// `copies_elsewhere` verified copies lie on distinct other devices, one of them offline (never
/// fewer than guarantee 5's floor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LeavePlace {
    /// The place to leave.
    pub place: PlaceId,
    /// The moment from which it may be left.
    pub not_before: CalendarMs,
    /// Verified copies wanted on distinct other devices before leaving.
    pub copies_elsewhere: u8,
}

/// What a rule wants for the objects it matches.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlacementTarget {
    /// Copies wanted per level and medium.
    pub copies: Vec<CopiesWanted>,
    /// Fresh copies wanted at places declared offline-only.
    pub offline_min: u8,
    /// Fresh copies wanted at a site other than the home place's.
    pub off_site_min: u8,
    /// How long to keep an object from the moment the policy is applied to it.
    pub retain_for: Option<DurationMs>,
    /// A place to leave.
    pub leave: Option<LeavePlace>,
}

/// One rule: a selector and a target.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlacementRule {
    /// The objects it is about.
    pub selector: LabelSelector,
    /// What it wants.
    pub target: PlacementTarget,
    /// True for a protective rule: it wins over any other, so nothing is removed from the
    /// objects it matches and no place is left.
    pub protective: bool,
}

/// The whole policy: rules in order, and the approvers a removal needs.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Policy {
    /// The rules, in order. The first that matches gives the retention and the place to
    /// leave; copies wanted are the most any matching rule wants.
    pub rules: Vec<PlacementRule>,
    /// Distinct approvers every removal needs, at least one.
    pub approvers_min: u8,
}

impl Default for Policy {
    fn default() -> Policy {
        Policy {
            rules: Vec::new(),
            approvers_min: 1,
        }
    }
}

/// Why a policy was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PolicyProblem {
    /// More rules than `RULES_MAX`.
    TooManyRules,
    /// No approver required: every removal needs at least one.
    NoApprover,
    /// A rule's selector is out of its limits.
    Selector {
        /// The rule, from 0.
        rule: usize,
        /// What is wrong.
        problem: SelectorProblem,
    },
    /// A rule wants more copy wishes than `COPY_WISHES_MAX`.
    TooManyCopyWishes {
        /// The rule.
        rule: usize,
    },
    /// A protective rule leaves a place.
    ProtectiveLeaves {
        /// The rule.
        rule: usize,
    },
}

impl Policy {
    /// Checks the policy's limits.
    ///
    /// # Errors
    /// The first problem found.
    pub fn check(&self) -> Result<(), PolicyProblem> {
        if self.rules.len() > RULES_MAX {
            return Err(PolicyProblem::TooManyRules);
        }
        if self.approvers_min == 0 {
            return Err(PolicyProblem::NoApprover);
        }
        for (rule, each) in self.rules.iter().enumerate() {
            each.selector
                .check()
                .map_err(|problem| PolicyProblem::Selector { rule, problem })?;
            if each.target.copies.len() > COPY_WISHES_MAX {
                return Err(PolicyProblem::TooManyCopyWishes { rule });
            }
            if each.protective && each.target.leave.is_some() {
                return Err(PolicyProblem::ProtectiveLeaves { rule });
            }
        }
        Ok(())
    }
}

impl Encode for CopiesWanted {
    fn encode(&self, out: &mut Encoder) {
        self.level.encode(out);
        out.option(self.media.as_ref());
        out.u64(u64::from(self.count));
    }
}

impl Decode for CopiesWanted {
    fn decode(input: &mut Decoder<'_>) -> Result<CopiesWanted, DecodeError> {
        Ok(CopiesWanted {
            level: DomainLevel::decode(input)?,
            media: input.option()?,
            count: input.narrow()?,
        })
    }
}

impl Encode for LeavePlace {
    fn encode(&self, out: &mut Encoder) {
        self.place.encode(out);
        self.not_before.encode(out);
        out.u64(u64::from(self.copies_elsewhere));
    }
}

impl Decode for LeavePlace {
    fn decode(input: &mut Decoder<'_>) -> Result<LeavePlace, DecodeError> {
        Ok(LeavePlace {
            place: PlaceId::decode(input)?,
            not_before: CalendarMs::decode(input)?,
            copies_elsewhere: input.narrow()?,
        })
    }
}

impl Encode for PlacementTarget {
    fn encode(&self, out: &mut Encoder) {
        out.list(&self.copies);
        out.u64(u64::from(self.offline_min));
        out.u64(u64::from(self.off_site_min));
        out.option(self.retain_for.as_ref());
        out.option(self.leave.as_ref());
    }
}

impl Decode for PlacementTarget {
    fn decode(input: &mut Decoder<'_>) -> Result<PlacementTarget, DecodeError> {
        Ok(PlacementTarget {
            copies: input.list()?,
            offline_min: input.narrow()?,
            off_site_min: input.narrow()?,
            retain_for: input.option()?,
            leave: input.option()?,
        })
    }
}

impl Encode for PlacementRule {
    fn encode(&self, out: &mut Encoder) {
        self.selector.encode(out);
        self.target.encode(out);
        out.bool(self.protective);
    }
}

impl Decode for PlacementRule {
    fn decode(input: &mut Decoder<'_>) -> Result<PlacementRule, DecodeError> {
        Ok(PlacementRule {
            selector: LabelSelector::decode(input)?,
            target: PlacementTarget::decode(input)?,
            protective: input.bool()?,
        })
    }
}

impl Encode for Policy {
    fn encode(&self, out: &mut Encoder) {
        out.list(&self.rules);
        out.u64(u64::from(self.approvers_min));
    }
}

impl Decode for Policy {
    fn decode(input: &mut Decoder<'_>) -> Result<Policy, DecodeError> {
        let at = input.position();
        let policy = Policy {
            rules: input.list()?,
            approvers_min: input.narrow()?,
        };
        policy.check().map_err(|_| DecodeError::BadNumber { at })?;
        Ok(policy)
    }
}
