//! The 3-2-1 picture of an object: at least three copies, on at least two kinds of medium, at
//! least one of them offline or at another site. Counted as guarantee 4 counts: only copies
//! verified within their place's maximum age, once per distinct domain node at the counting
//! level. A node gives at most one kind of medium (the lowest declared kind among its places),
//! and an unknown medium is no kind, so the kinds never outnumber the copies.

use std::collections::{BTreeMap, BTreeSet};

use crate::base::ids::DomainId;
use crate::base::units::TimeMs;
use crate::ledger::count::is_fresh;
use crate::model::attributes::MediaKind;
use crate::model::domain::DomainLevel;
use crate::model::object::ObjectRecord;
use crate::model::places::PlaceTable;

/// Copies the 3-2-1 rule asks for.
pub const RULE_COPIES: u64 = 3;
/// Kinds of medium the 3-2-1 rule asks for.
pub const RULE_MEDIA_KINDS: u64 = 2;
/// Copies offline or at another site the 3-2-1 rule asks for.
pub const RULE_AWAY: u64 = 1;

/// How an object's fresh copies are spread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Spread {
    /// Distinct nodes at the counting level holding a fresh copy: the valid count.
    pub copies: u64,
    /// Distinct declared kinds of medium among those nodes.
    pub media_kinds: u64,
    /// Nodes whose fresh copy is at a place declared offline.
    pub offline: u64,
    /// Distinct sites holding a fresh copy.
    pub sites: u64,
}

/// Which parts of the 3-2-1 rule an object meets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ThreeTwoOne {
    /// At least three valid copies.
    pub copies: bool,
    /// On at least two kinds of medium.
    pub media: bool,
    /// At least one copy offline, or copies at two sites or more (one is then off-site).
    pub away: bool,
}

impl ThreeTwoOne {
    /// True when all three parts hold.
    #[must_use]
    pub const fn all(self) -> bool {
        self.copies && self.media && self.away
    }
}

impl Spread {
    /// The parts of the 3-2-1 rule this spread meets.
    #[must_use]
    pub const fn rule(self) -> ThreeTwoOne {
        let off_site = self.sites.saturating_sub(1);
        ThreeTwoOne {
            copies: self.copies >= RULE_COPIES,
            media: self.media_kinds >= RULE_MEDIA_KINDS,
            away: self.offline.saturating_add(off_site) >= RULE_AWAY,
        }
    }
}

/// What one node at the counting level holds: its lowest declared kind of medium, and whether a
/// fresh copy on it is offline.
#[derive(Clone, Copy, Debug, Default)]
struct NodeSeen {
    media: Option<MediaKind>,
    offline: bool,
}

/// How the object's fresh copies are spread over nodes at `level`, at `now`.
#[must_use]
pub fn spread(
    record: &ObjectRecord,
    table: &PlaceTable,
    level: DomainLevel,
    now: TimeMs,
) -> Spread {
    let mut nodes: BTreeMap<DomainId, NodeSeen> = BTreeMap::new();
    let mut sites: BTreeSet<DomainId> = BTreeSet::new();
    for copy in record.copies.iter().filter(|c| is_fresh(c, table, now)) {
        let Some(node) = table.node_at(copy.place, level) else {
            continue;
        };
        if let Some(site) = table.node_at(copy.place, DomainLevel::Site) {
            let _new = sites.insert(site);
        }
        let attributes = table.attributes(copy.place);
        let seen = nodes.entry(node).or_default();
        seen.offline = seen.offline || attributes.offline;
        if attributes.media.is_known() {
            let lowest = seen
                .media
                .map_or(attributes.media, |m| m.min(attributes.media));
            seen.media = Some(lowest);
        }
    }
    let kinds: BTreeSet<MediaKind> = nodes.values().filter_map(|seen| seen.media).collect();
    Spread {
        copies: count_of(nodes.len()),
        media_kinds: count_of(kinds.len()),
        offline: count_of(nodes.values().filter(|seen| seen.offline).count()),
        sites: count_of(sites.len()),
    }
}

/// A length as a count.
fn count_of(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}
