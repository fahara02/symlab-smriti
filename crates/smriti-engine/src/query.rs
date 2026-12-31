//! Queries over the index: counts and bytes by label value and protection, the objects a failed
//! domain node would leave without enough copies, the objects below their target, and the oldest
//! check by label value. Every query reads the records one at a time in id order and gives its
//! rows to a visitor, which may stop it; queries that group keep at most `groups_max` groups and
//! fail with a typed error beyond, so memory stays bounded whatever the archive's size. Rows
//! come in a fixed order: the same index gives the same rows.
//!
//! Copies are counted as guarantee 4 counts them, with the core's own functions.

use std::collections::BTreeMap;
use std::ops::ControlFlow;

use smriti_core::{
    CopyState, DecodeError, DomainId, DomainLevel, Label, LabelProblem, ObjectId, ObjectRecord,
    PlaceId, PlaceTable, TimeMs, check_key, label_value, valid_count,
};

use crate::index::Index;

/// The most groups a grouping query keeps by default.
pub const GROUPS_MAX_DEFAULT: usize = 4_096;

/// How well an object is kept, judged at a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Protection {
    /// At least its target of valid copies.
    Protected,
    /// Two valid copies or more, below its target.
    BelowTarget,
    /// One valid copy or none, with at least one copy last seen intact (a check too old).
    AtRisk,
    /// No copy last seen intact.
    Lost,
}

/// What a query judges by: the counting level, the copies target and the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryRule {
    /// The level copies are counted at.
    pub level: DomainLevel,
    /// The copies target.
    pub target: u64,
    /// The moment.
    pub now: TimeMs,
}

/// Why a query could not answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum QueryError {
    /// An index record did not read back: a bug, reported.
    Index(DecodeError),
    /// More groups than the query may keep.
    TooManyGroups {
        /// The bound.
        max: usize,
    },
    /// A label key that is not valid.
    Key(LabelProblem),
    /// A domain node that is not declared.
    UnknownNode(DomainId),
}

impl From<DecodeError> for QueryError {
    fn from(error: DecodeError) -> Self {
        QueryError::Index(error)
    }
}

/// One row of `status_by_label`: the objects with one value of the key and one protection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LabelRow {
    /// The value; none for objects without the key.
    pub value: Option<String>,
    /// The protection.
    pub protection: Protection,
    /// How many objects.
    pub objects: u64,
    /// Their bytes.
    pub bytes: u64,
}

/// One row of `lost_if`: an object a failed node would leave below the bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LossRow {
    /// The object.
    pub object: ObjectId,
    /// Its size.
    pub bytes: u64,
    /// Its valid copies now.
    pub valid_now: u64,
    /// Its valid copies once every place under the node is gone.
    pub valid_after: u64,
}

/// One row of `below_target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BelowRow {
    /// The object.
    pub object: ObjectId,
    /// Its size.
    pub bytes: u64,
    /// Its valid copies.
    pub valid: u64,
    /// Its protection: below target, at risk or lost.
    pub protection: Protection,
}

/// One row of `oldest_check_by_label`: the copy checked longest ago among the objects with one
/// value of the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OldestRow {
    /// The value; none for objects without the key.
    pub value: Option<String>,
    /// The object.
    pub object: ObjectId,
    /// The place of the copy.
    pub place: PlaceId,
    /// When that copy was last verified.
    pub at: TimeMs,
}

/// The protection of one object.
#[must_use]
pub fn protection(record: &ObjectRecord, table: &PlaceTable, rule: QueryRule) -> Protection {
    let valid = valid_count(record, table, rule.level, rule.now);
    if valid >= rule.target {
        return Protection::Protected;
    }
    if valid >= 2 {
        return Protection::BelowTarget;
    }
    let seen_intact = record
        .copies
        .iter()
        .any(|copy| matches!(copy.state, CopyState::Verified { .. }));
    if seen_intact {
        Protection::AtRisk
    } else {
        Protection::Lost
    }
}

/// The value of `key` among labels, as a row shows it.
fn value_of(labels: &[Label], key: &str) -> Option<String> {
    label_value(labels, key).map(str::to_owned)
}

/// Adds to the group of `key`, refusing a new group past `max`.
fn group<K: Ord, V: Default>(
    groups: &mut BTreeMap<K, V>,
    key: K,
    max: usize,
) -> Result<&mut V, QueryError> {
    if !groups.contains_key(&key) && groups.len() >= max {
        return Err(QueryError::TooManyGroups { max });
    }
    Ok(groups.entry(key).or_default())
}

impl Index {
    /// Counts and bytes by value of `key` and protection, ordered by value (objects without
    /// the key first) then protection.
    pub fn status_by_label(
        &self,
        key: &str,
        (rule, groups_max): (QueryRule, usize),
        visit: &mut dyn FnMut(&LabelRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        check_key(key).map_err(QueryError::Key)?;
        let mut groups: BTreeMap<(Option<String>, Protection), (u64, u64)> = BTreeMap::new();
        for record in self.records() {
            let record = record?;
            let value = value_of(&self.labels(record.object), key);
            let judged = protection(&record, self.places(), rule);
            let counts = group(&mut groups, (value, judged), groups_max)?;
            counts.0 = counts.0.saturating_add(1);
            counts.1 = counts.1.saturating_add(record.size.0);
        }
        for ((value, protection), (objects, bytes)) in groups {
            let row = LabelRow {
                value,
                protection,
                objects,
                bytes,
            };
            if visit(&row).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The objects that would keep fewer than `below` valid copies if every place under `node`
    /// (a site, a device, a disk of a group, which stands for its whole device, or a volume)
    /// were lost, in id order. `below` 1 gives the objects that would be lost.
    pub fn lost_if(
        &self,
        node: DomainId,
        (rule, below): (QueryRule, u64),
        visit: &mut dyn FnMut(&LossRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        let table = self.places();
        if table.domain(node).is_none() {
            return Err(QueryError::UnknownNode(node));
        }
        for record in self.records() {
            let mut record = record?;
            let valid_now = valid_count(&record, table, rule.level, rule.now);
            record
                .copies
                .retain(|copy| !table.is_under(copy.place, node));
            let valid_after = valid_count(&record, table, rule.level, rule.now);
            if valid_after >= below {
                continue;
            }
            let row = LossRow {
                object: record.object,
                bytes: record.size.0,
                valid_now,
                valid_after,
            };
            if visit(&row).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// The objects below their target, in id order; with `filter`, only those whose label of
    /// the filter's key has the filter's value.
    pub fn below_target(
        &self,
        filter: Option<&Label>,
        rule: QueryRule,
        visit: &mut dyn FnMut(&BelowRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        if let Some(filter) = filter {
            check_key(&filter.key).map_err(QueryError::Key)?;
        }
        for record in self.records() {
            let record = record?;
            let wanted = filter.is_none_or(|filter| {
                label_value(&self.labels(record.object), &filter.key) == Some(filter.value.as_str())
            });
            let judged = protection(&record, self.places(), rule);
            if !wanted || judged == Protection::Protected {
                continue;
            }
            let row = BelowRow {
                object: record.object,
                bytes: record.size.0,
                valid: valid_count(&record, self.places(), rule.level, rule.now),
                protection: judged,
            };
            if visit(&row).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// For each value of `key` (objects without the key first), the verified copy checked
    /// longest ago; ties go to the lowest object id, then place id. Values whose objects have
    /// no verified copy give no row.
    pub fn oldest_check_by_label(
        &self,
        key: &str,
        groups_max: usize,
        visit: &mut dyn FnMut(&OldestRow) -> ControlFlow<()>,
    ) -> Result<(), QueryError> {
        check_key(key).map_err(QueryError::Key)?;
        let mut oldest: BTreeMap<Option<String>, Option<(TimeMs, ObjectId, PlaceId)>> =
            BTreeMap::new();
        for record in self.records() {
            let record = record?;
            let Some(found) = oldest_copy(&record) else {
                continue;
            };
            let value = value_of(&self.labels(record.object), key);
            let kept = group(&mut oldest, value, groups_max)?;
            if kept.is_none_or(|before| found < before) {
                *kept = Some(found);
            }
        }
        for (value, found) in oldest {
            let Some((at, object, place)) = found else {
                continue;
            };
            let row = OldestRow {
                value,
                object,
                place,
                at,
            };
            if visit(&row).is_break() {
                break;
            }
        }
        Ok(())
    }
}

/// The verified copy of the record checked longest ago, lowest place first on a tie.
fn oldest_copy(record: &ObjectRecord) -> Option<(TimeMs, ObjectId, PlaceId)> {
    record
        .copies
        .iter()
        .filter_map(|copy| match copy.state {
            CopyState::Verified { at } => Some((at, record.object, copy.place)),
            CopyState::Damaged { .. }
            | CopyState::Missing { .. }
            | CopyState::SetAside
            | CopyState::Removed => None,
        })
        .min()
}
