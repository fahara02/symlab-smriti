//! What governance shows without doing anything: the dry run of a command set, the list of
//! objects whose retention ended, and the certificate body of a finished removal. Pure
//! functions over the index and the book: a dry run cannot have an effect, for nothing here can
//! write.

use std::collections::BTreeSet;

use crate::base::ids::ObjectId;
use crate::base::units::ByteCount;
use crate::ledger::governance::book::GovernanceBook;
use crate::ledger::governance::estate::{Estate, PolicyPicture, gone};
use crate::ledger::governance::planner::{
    GovernError, GovernanceCommand, LeftOut, Plan, RecordSource, plan,
};
use crate::model::governance::certificate::{CertificateBody, RemovalCause};
use crate::model::governance::fact::GovernanceFact;
use crate::model::governance::object::ViewState;
use crate::model::governance::selector::LabelLookup;
use crate::model::governance::words::CalendarMs;
use crate::model::object::{CopyState, ObjectRecord};
use crate::model::record::Link;

/// What a command set would do.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct DryRunReport {
    /// Facts it would journal.
    pub facts: u64,
    /// Objects its facts are about.
    pub objects_touched: u64,
    /// Their bytes.
    pub bytes_touched: ByteCount,
    /// Copies it would remove.
    pub copies_removed: u64,
    /// Objects it would remove from every place.
    pub objects_removed_everywhere: u64,
    /// Bytes it would free: each object's size once per copy removed.
    pub bytes_freed: ByteCount,
    /// Objects left out, sorted by object, then reason.
    pub left_out: Vec<LeftOut>,
    /// The 3-2-1 picture before.
    pub before: PolicyPicture,
    /// The 3-2-1 picture after.
    pub after: PolicyPicture,
}

/// The dry run of a command set: the same plan as the real run, reported, never journaled.
///
/// # Errors
/// As `plan`.
pub fn dry_run(
    source: &dyn RecordSource,
    labels: &dyn LabelLookup,
    estate: &Estate<'_>,
    commands: &[GovernanceCommand],
) -> Result<DryRunReport, GovernError> {
    let planned = plan(source, labels, estate, commands)?;
    let mut report = DryRunReport {
        facts: count(planned.facts.len()),
        copies_removed: count(removed_copies(&planned).len()),
        ..DryRunReport::default()
    };
    let mut left_out = planned.left_out.clone();
    left_out.sort();
    left_out.dedup();
    report.left_out = left_out;
    touched(source, &planned, &mut report);
    pictures(source, estate, &planned, &mut report);
    Ok(report)
}

/// The copies the plan removes, now or after the holding area, each once.
fn removed_copies(planned: &Plan) -> BTreeSet<(ObjectId, crate::base::ids::PlaceId)> {
    let held = planned.held_for_purge.iter();
    held.chain(planned.approvals.iter()).copied().collect()
}

/// A length as a count.
fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// Counts the objects and bytes the plan touches, frees, and removes everywhere.
fn touched(source: &dyn RecordSource, planned: &Plan, report: &mut DryRunReport) {
    let objects: BTreeSet<ObjectId> = planned.facts.iter().filter_map(|f| f.object()).collect();
    let size = |object: ObjectId| source.record(object).map_or(0, |record| record.size.0);
    report.objects_touched = count(objects.len());
    let bytes = objects
        .iter()
        .fold(0_u64, |sum, object| sum.saturating_add(size(*object)));
    report.bytes_touched = ByteCount(bytes);
    let freed = removed_copies(planned)
        .iter()
        .fold(0_u64, |sum, (object, _)| sum.saturating_add(size(*object)));
    report.bytes_freed = ByteCount(freed);
    let everywhere = planned.facts.iter().filter(|fact| {
        matches!(fact, GovernanceFact::RemovalAuthorized { authorization, .. }
            if authorization.cause == RemovalCause::EndOfRetention && authorization.left.is_empty())
    });
    report.objects_removed_everywhere = count(everywhere.count());
}

/// The 3-2-1 pictures before and after the plan.
fn pictures(
    source: &dyn RecordSource,
    estate: &Estate<'_>,
    planned: &Plan,
    report: &mut DryRunReport,
) {
    let after_estate = Estate {
        book: &planned.book,
        ..*estate
    };
    for object in source.object_ids() {
        let Some(record) = source.record(object) else {
            continue;
        };
        report.before.add(&record, estate);
        let after = planned.changed.get(&object).unwrap_or(&record);
        report.after.add(after, &after_estate);
    }
}

/// How a view sees the copy of `record` at `place`: the hook the views read. A view shows a
/// copy only while it is `Kept`.
#[must_use]
pub fn removal_view_state(record: &ObjectRecord, place: crate::base::ids::PlaceId) -> ViewState {
    let removed = record.copy_at(place) == Some(CopyState::Removed);
    record.governance.view_state(place, removed)
}

/// An object whose retention ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DueEntry {
    /// When its retention ended.
    pub until: CalendarMs,
    /// The object.
    pub object: ObjectId,
    /// True while a named hold covers it.
    pub held: bool,
    /// True while a removal of it is authorized and not yet certified.
    pub authorized: bool,
}

/// The objects whose retention ended at `today` and that still have a copy, in order of the
/// end, then of the object: the same list for the same index, whatever the order it was built.
#[must_use]
pub fn due(
    source: &dyn RecordSource,
    labels: &dyn LabelLookup,
    book: &GovernanceBook,
    today: CalendarMs,
) -> Vec<DueEntry> {
    let mut list: Vec<DueEntry> = source
        .object_ids()
        .into_iter()
        .filter_map(|object| source.record(object))
        .filter(|record| !gone(record) && record.governance.retention_ended(today))
        .filter_map(|record| {
            let until = record.governance.retention_until?;
            let held = !book
                .blocking_holds(&record, &labels.labels(record.object))
                .is_empty();
            let authorized = record.governance.authorization.is_some();
            let object = record.object;
            Some(DueEntry {
                until,
                object,
                held,
                authorized,
            })
        })
        .collect();
    list.sort();
    list
}

/// The body of the certificate of the object's authorized removal, once every copy it named is
/// removed; none before.
#[must_use]
pub fn finished_removal(
    record: &ObjectRecord,
    issued_at: CalendarMs,
    journal_head: Option<Link>,
) -> Option<CertificateBody> {
    let authorization = record.governance.authorization.as_ref()?;
    let purge_started_at = record.governance.purge_started?;
    let all_removed = authorization
        .places
        .iter()
        .all(|place| record.copy_at(*place) == Some(CopyState::Removed));
    if !all_removed {
        return None;
    }
    let copies = u64::try_from(authorization.places.len()).unwrap_or(u64::MAX);
    Some(CertificateBody {
        object: record.object,
        size: record.size,
        cause: authorization.cause,
        removed_from: authorization.places.clone(),
        left: authorization.left.clone(),
        bytes_freed: ByteCount(record.size.0.saturating_mul(copies)),
        approvers: authorization.approvers.clone(),
        unreachable_override: authorization.unreachable_override.clone(),
        authorized_at: authorization.at,
        purge_started_at,
        issued_at,
        journal_head,
        keys_destroyed: Vec::new(),
    })
}
