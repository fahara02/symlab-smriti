//! Objects as the API shows them: each copy with the archive's own counting rule, the 3-2-1
//! picture of the whole archive, and the filtered, paged lists.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use smriti_core::{
    CopyRecord, CopyState, DomainLevel, ObjectId, ObjectRecord, PlaceTable, TimeMs, is_fresh,
};
use smriti_engine::Index;

use crate::error::{ApiError, Code};
use crate::ids::{object_text, parse_object, place_text};

/// How copies are counted: the archive's level, target and present moment.
#[derive(Clone, Copy, Debug)]
pub struct Rule<'a> {
    /// The places and their tree.
    pub table: &'a PlaceTable,
    /// The counting level.
    pub level: DomainLevel,
    /// Copies wanted.
    pub target: u64,
    /// The present moment.
    pub now: TimeMs,
}

impl Rule<'_> {
    /// For each copy (sorted by place), whether it counts: fresh, on a declared node, and the
    /// first such copy on its node.
    pub fn counted(&self, record: &ObjectRecord) -> Vec<(CopyRecord, bool)> {
        let mut copies = record.copies.clone();
        copies.sort_by_key(|copy| copy.place);
        let mut nodes = BTreeSet::new();
        copies
            .into_iter()
            .map(|copy| {
                let node = self.table.node_at(copy.place, self.level);
                let counts = is_fresh(&copy, self.table, self.now)
                    && node.is_some_and(|node| nodes.insert(node));
                (copy, counts)
            })
            .collect()
    }

    /// Copies that count.
    pub fn valid(&self, record: &ObjectRecord) -> u64 {
        let found = self
            .counted(record)
            .iter()
            .filter(|(_, counts)| *counts)
            .count();
        u64::try_from(found).unwrap_or(u64::MAX)
    }

    /// True when a counted copy lies at an offline place.
    fn offline_copy(&self, record: &ObjectRecord) -> bool {
        self.counted(record).iter().any(|(copy, counts)| {
            *counts
                && self
                    .table
                    .place(copy.place)
                    .is_some_and(|place| place.offline_only)
        })
    }
}

/// The wire name of a copy's state and the moment of its read.
pub fn state_of(state: CopyState) -> (&'static str, Option<u64>) {
    let at = state.at().map(|at| at.0);
    let name = match state {
        CopyState::Verified { .. } => "verified",
        CopyState::Damaged { .. } => "damaged",
        CopyState::Missing { .. } => "missing",
        CopyState::SetAside => "set_aside",
        CopyState::Removed => "removed",
    };
    (name, at)
}

/// One object's record as answered.
pub fn record_json(record: &ObjectRecord, rule: &Rule<'_>, holds: u64) -> Value {
    let copies: Vec<Value> = rule
        .counted(record)
        .into_iter()
        .map(|(copy, counts)| {
            let (state, checked_ms) = state_of(copy.state);
            json!({ "place": place_text(copy.place), "state": state,
                "checked_ms": checked_ms, "counts": counts })
        })
        .collect();
    let approvals: Vec<String> = record.approvals.iter().copied().map(place_text).collect();
    json!({
        "object": object_text(record.object),
        "found": true,
        "size": record.size.0,
        "derived_from": record.derived_from.map(object_text),
        "superseded_by": record.superseded_by.map(object_text),
        "withdrawn": record.withdrawn,
        "held": record.held,
        "valid_copies": rule.valid(record),
        "target": rule.target,
        "copies": copies,
        "holds": holds,
        "approvals": approvals,
    })
}

/// Objects and bytes.
#[derive(Clone, Copy, Debug, Default)]
struct Tally {
    objects: u64,
    bytes: u64,
}

impl Tally {
    fn add(&mut self, bytes: u64) {
        self.objects = self.objects.saturating_add(1);
        self.bytes = self.bytes.saturating_add(bytes);
    }

    fn to_json(self) -> Value {
        json!({ "objects": self.objects, "bytes": self.bytes })
    }
}

/// The 3-2-1 picture of the whole archive.
pub fn protection(index: &Index, rule: &Rule<'_>) -> Result<Value, ApiError> {
    let (mut meeting, mut below, mut offline) =
        (Tally::default(), Tally::default(), Tally::default());
    for object in index.objects() {
        let Some(record) = index.record(object).map_err(internal)? else {
            continue;
        };
        let size = record.size.0;
        if rule.valid(&record) >= rule.target {
            meeting.add(size);
        } else {
            below.add(size);
        }
        if rule.offline_copy(&record) {
            offline.add(size);
        }
    }
    Ok(json!({
        "target": rule.target,
        "meeting_target": meeting.to_json(),
        "below_target": below.to_json(),
        "offline_copy": offline.to_json(),
        "three_two_one": null,
    }))
}

/// An index record that does not read back.
pub fn internal(error: smriti_core::DecodeError) -> ApiError {
    ApiError::new(
        Code::Internal,
        format!("an index record did not read back: {error:?}"),
    )
}

/// Which objects a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    /// Every object.
    All,
    /// Fewer valid copies than the target.
    BelowTarget,
    /// A damaged or missing copy.
    Damaged,
    /// Held.
    Held,
    /// Every object, oldest check first.
    OldestCheck,
}

impl Filter {
    /// The filter named `name`.
    pub fn parse(name: &str) -> Option<Filter> {
        match name {
            "all" => Some(Filter::All),
            "below_target" => Some(Filter::BelowTarget),
            "damaged" => Some(Filter::Damaged),
            "held" => Some(Filter::Held),
            "oldest_check" => Some(Filter::OldestCheck),
            _ => None,
        }
    }

    fn admits(self, record: &ObjectRecord, rule: &Rule<'_>) -> bool {
        match self {
            Filter::All | Filter::OldestCheck => true,
            Filter::BelowTarget => rule.valid(record) < rule.target,
            Filter::Damaged => record.copies.iter().any(|copy| {
                matches!(
                    copy.state,
                    CopyState::Damaged { .. } | CopyState::Missing { .. }
                )
            }),
            Filter::Held => record.held,
        }
    }
}

/// One page of a list: ids and the cursor of the next page.
pub fn list_page(
    index: &Index,
    rule: &Rule<'_>,
    (filter, after, limit): (Filter, Option<&str>, usize),
    label: Option<&(String, String)>,
) -> Result<Value, ApiError> {
    let ids = if filter == Filter::OldestCheck {
        oldest_check_page(index, after, limit)?
    } else {
        id_page(index, rule, (filter, after, limit), label)?
    };
    let next = if ids.len() < limit {
        Value::Null
    } else {
        ids.last().map_or(Value::Null, |(cursor, _)| json!(cursor))
    };
    let objects: Vec<String> = ids.into_iter().map(|(_, id)| object_text(id)).collect();
    Ok(json!({ "objects": objects, "next": next }))
}

fn bad_cursor() -> ApiError {
    ApiError::field("after", "the cursor is not one this list gave")
}

/// Ascending ids after the cursor (`i<hex>`), filtered.
fn id_page(
    index: &Index,
    rule: &Rule<'_>,
    (filter, after, limit): (Filter, Option<&str>, usize),
    label: Option<&(String, String)>,
) -> Result<Vec<(String, ObjectId)>, ApiError> {
    let start = match after {
        None => None,
        Some(cursor) => Some(
            cursor
                .strip_prefix('i')
                .and_then(parse_object)
                .ok_or_else(bad_cursor)?,
        ),
    };
    let mut page = Vec::new();
    for object in index
        .objects()
        .filter(|object| start.is_none_or(|start| *object > start))
    {
        if page.len() >= limit {
            break;
        }
        let Some(record) = index.record(object).map_err(internal)? else {
            continue;
        };
        let labelled = label.is_none_or(|(key, value)| {
            index
                .labels(object)
                .iter()
                .any(|kept| kept.key == *key && kept.value == *value)
        });
        if labelled && filter.admits(&record, rule) {
            page.push((format!("i{}", object_text(object)), object));
        }
    }
    Ok(page)
}

/// The oldest moment a live copy of the object was read; 0 when never.
fn oldest_check(record: &ObjectRecord) -> u64 {
    record
        .copies
        .iter()
        .filter(|copy| !matches!(copy.state, CopyState::Removed | CopyState::SetAside))
        .filter_map(|copy| copy.state.at())
        .map(|at| at.0)
        .min()
        .unwrap_or(0)
}

/// Objects by oldest check, then id, after the cursor (`c<ms>-<hex>`).
fn oldest_check_page(
    index: &Index,
    after: Option<&str>,
    limit: usize,
) -> Result<Vec<(String, ObjectId)>, ApiError> {
    let start = match after {
        None => None,
        Some(cursor) => Some(parse_check_cursor(cursor).ok_or_else(bad_cursor)?),
    };
    let mut keyed = Vec::new();
    for object in index.objects() {
        if let Some(record) = index.record(object).map_err(internal)? {
            keyed.push((oldest_check(&record), object));
        }
    }
    keyed.sort();
    Ok(keyed
        .into_iter()
        .filter(|key| start.is_none_or(|start| *key > start))
        .take(limit)
        .map(|(at, object)| (format!("c{at}-{}", object_text(object)), object))
        .collect())
}

fn parse_check_cursor(cursor: &str) -> Option<(u64, ObjectId)> {
    let (at, object) = cursor.strip_prefix('c')?.split_once('-')?;
    Some((at.parse().ok()?, parse_object(object)?))
}
