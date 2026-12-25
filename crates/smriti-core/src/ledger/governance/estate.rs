//! The policy read for one object, and the 3-2-1 picture. The effective target of an object is
//! the most any matching rule wants of each kind of copy; the first matching rule gives the
//! retention and the place to leave; a matching protective rule forbids leaving and removal.
//! The picture counts objects with three fresh copies on distinct devices, on two media, one of
//! them off-site.

use std::collections::BTreeSet;

use crate::base::ids::{DomainId, PlaceId};
use crate::base::units::{ByteCount, DurationMs, TimeMs};
use crate::ledger::count::{RemovalRule, is_fresh};
use crate::ledger::governance::book::GovernanceBook;
use crate::model::domain::DomainLevel;
use crate::model::governance::media::{MediaKind, PlaceMedia};
use crate::model::governance::policy::{CopiesWanted, LeavePlace, Policy};
use crate::model::governance::selector::Labels;
use crate::model::governance::settings::GovernanceKey;
use crate::model::governance::words::CalendarMs;
use crate::model::object::{CopyRecord, CopyState, ObjectRecord};
use crate::model::places::PlaceTable;

/// Everything a governance decision reads besides the object: the places, the book, which
/// places are reachable, the home place, the moments, and guarantee 5's floor.
#[derive(Clone, Copy)]
pub struct Estate<'a> {
    /// The declared places and domains.
    pub table: &'a PlaceTable,
    /// The governance book.
    pub book: &'a GovernanceBook,
    /// The medium of each place and whether it is offline.
    pub media: &'a dyn PlaceMedia,
    /// The places reachable now.
    pub reachable: &'a [PlaceId],
    /// The home place: off-site means at a site other than its.
    pub home: PlaceId,
    /// The moment on the host's clock, for the freshness of checks.
    pub now: TimeMs,
    /// The moment on the calendar, for retention and leaving.
    pub today: CalendarMs,
    /// Guarantee 5's floor: no removal is authorized below it.
    pub floor: RemovalRule,
}

/// What the matching rules want of one object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effective {
    /// Copies wanted per level and medium: the most any matching rule wants.
    pub copies: Vec<CopiesWanted>,
    /// Offline copies wanted: the most.
    pub offline_min: u8,
    /// Off-site copies wanted: the most.
    pub off_site_min: u8,
    /// The retention of the first matching rule that gives one, with its position.
    pub retain: Option<(u32, DurationMs)>,
    /// The place to leave of the first matching rule that gives one.
    pub leave: Option<LeavePlace>,
    /// The first matching protective rule, by position.
    pub protective: Option<u32>,
}

/// Reads the policy for an object with `labels`.
#[must_use]
pub fn effective(policy: &Policy, labels: &Labels) -> Effective {
    let mut out = Effective::default();
    let matching = policy
        .rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.selector.matches(labels));
    for (position, rule) in matching {
        let position = u32::try_from(position).unwrap_or(u32::MAX);
        let target = &rule.target;
        for wanted in &target.copies {
            raise(&mut out.copies, *wanted);
        }
        out.offline_min = out.offline_min.max(target.offline_min);
        out.off_site_min = out.off_site_min.max(target.off_site_min);
        if out.retain.is_none() {
            out.retain = target.retain_for.map(|duration| (position, duration));
        }
        if out.leave.is_none() {
            out.leave = target.leave;
        }
        if rule.protective && out.protective.is_none() {
            out.protective = Some(position);
        }
    }
    out
}

/// Keeps the larger count of copies wanted at one level and medium.
fn raise(copies: &mut Vec<CopiesWanted>, wanted: CopiesWanted) {
    let same = |each: &&mut CopiesWanted| each.level == wanted.level && each.media == wanted.media;
    match copies.iter_mut().find(same) {
        Some(each) => each.count = each.count.max(wanted.count),
        None => copies.push(wanted),
    }
}

/// The fresh copies of an object, less any at `without`.
fn fresh<'r>(
    record: &'r ObjectRecord,
    estate: &'r Estate<'_>,
    without: Option<PlaceId>,
) -> impl Iterator<Item = &'r CopyRecord> + 'r {
    record
        .copies
        .iter()
        .filter(move |copy| Some(copy.place) != without)
        .filter(move |copy| !record.governance.withheld(copy.place))
        .filter(move |copy| is_fresh(copy, estate.table, estate.now))
}

/// Distinct nodes at `level` of fresh copies on `media` (any when none), less `without`.
#[must_use]
pub fn nodes_on(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    (level, media): (DomainLevel, Option<MediaKind>),
    without: Option<PlaceId>,
) -> u64 {
    let nodes: BTreeSet<DomainId> = fresh(record, estate, without)
        .filter(|copy| media.is_none_or(|kind| estate.media.media(copy.place) == kind))
        .filter_map(|copy| estate.table.node_at(copy.place, level))
        .collect();
    u64::try_from(nodes.len()).unwrap_or(u64::MAX)
}

/// Fresh copies at offline-only places, on distinct devices, less `without`.
#[must_use]
pub fn offline_devices(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    without: Option<PlaceId>,
) -> u64 {
    let devices: BTreeSet<DomainId> = fresh(record, estate, without)
        .filter(|copy| estate.media.offline(copy.place))
        .filter_map(|copy| estate.table.node_at(copy.place, DomainLevel::Device))
        .collect();
    u64::try_from(devices.len()).unwrap_or(u64::MAX)
}

/// Fresh copies at sites other than the home place's, distinct sites, less `without`.
#[must_use]
pub fn off_site(record: &ObjectRecord, estate: &Estate<'_>, without: Option<PlaceId>) -> u64 {
    let home = estate.table.node_at(estate.home, DomainLevel::Site);
    let sites: BTreeSet<DomainId> = fresh(record, estate, without)
        .filter_map(|copy| estate.table.node_at(copy.place, DomainLevel::Site))
        .filter(|site| Some(*site) != home)
        .collect();
    u64::try_from(sites.len()).unwrap_or(u64::MAX)
}

/// True when the object, less its copy at `without`, still has all the effective target wants.
#[must_use]
pub fn meets(
    record: &ObjectRecord,
    estate: &Estate<'_>,
    want: &Effective,
    without: Option<PlaceId>,
) -> bool {
    let copies = want.copies.iter().all(|wanted| {
        nodes_on(record, estate, (wanted.level, wanted.media), without) >= u64::from(wanted.count)
    });
    copies
        && offline_devices(record, estate, without) >= u64::from(want.offline_min)
        && off_site(record, estate, without) >= u64::from(want.off_site_min)
}

/// True when every copy of the object is removed: nothing of it is left.
#[must_use]
pub fn gone(record: &ObjectRecord) -> bool {
    record
        .copies
        .iter()
        .all(|copy| copy.state == CopyState::Removed)
}

/// The 3-2-1 picture of a set of objects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolicyPicture {
    /// Objects with at least one copy not removed.
    pub objects: u64,
    /// Their bytes.
    pub bytes: ByteCount,
    /// Objects with three fresh copies on distinct devices, two media and one off-site.
    pub meeting: u64,
    /// Objects with fewer than three fresh copies on distinct devices.
    pub short_of_copies: u64,
    /// Objects with fresh copies on fewer than two media.
    pub short_of_media: u64,
    /// Objects with no fresh copy off-site.
    pub short_of_off_site: u64,
}

impl PolicyPicture {
    /// Counts one object in.
    pub fn add(&mut self, record: &ObjectRecord, estate: &Estate<'_>) {
        let kept = record.copies.iter().any(|copy| {
            copy.state != CopyState::Removed && !record.governance.withheld(copy.place)
        });
        if !kept {
            return;
        }
        self.objects = self.objects.saturating_add(1);
        self.bytes = ByteCount(self.bytes.0.saturating_add(record.size.0));
        let devices = nodes_on(record, estate, (DomainLevel::Device, None), None);
        let media: BTreeSet<MediaKind> = fresh(record, estate, None)
            .map(|copy| estate.media.media(copy.place))
            .filter(|kind| *kind != MediaKind::Unknown)
            .collect();
        let want = |key| estate.book.settings().get(key);
        let short_copies = devices < want(GovernanceKey::PictureCopiesMin);
        let media_count = u64::try_from(media.len()).unwrap_or(u64::MAX);
        let short_media = media_count < want(GovernanceKey::PictureMediaMin);
        let short_off_site =
            off_site(record, estate, None) < want(GovernanceKey::PictureOffSiteMin);
        self.short_of_copies = self.short_of_copies.saturating_add(u64::from(short_copies));
        self.short_of_media = self.short_of_media.saturating_add(u64::from(short_media));
        self.short_of_off_site = self
            .short_of_off_site
            .saturating_add(u64::from(short_off_site));
        let meeting = !(short_copies || short_media || short_off_site);
        self.meeting = self.meeting.saturating_add(u64::from(meeting));
    }
}
