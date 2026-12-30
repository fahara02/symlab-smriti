//! # smriti-core
//!
//! An archive that keeps files safe for decades across places that each fail, as a pure state
//! machine. Commands come in, each with its moment; a step comes out with numbered events,
//! wishes for the world (write, flush, publish, read and hash, hold, remove, append to the
//! journal, scan the index, compare with another engine and pull from it) and the next
//! deadline. The core has no clock, thread, input or
//! output and no dependency; the journal's chain hash is passed in.
//!
//! This file is the table of contents of the public API.
//!
//! ```
//! use smriti_core::*;
//!
//! struct Stand;
//! impl ChainHash for Stand {
//!     fn digest(&self, bytes: &[u8]) -> RecordHash {
//!         let mut out = [0; 32];
//!         out[..8].copy_from_slice(&fnv1a(bytes).to_le_bytes());
//!         RecordHash(out)
//!     }
//! }
//!
//! let settings = Settings::check(&SettingsDraft::new(PlaceId([7; 16]))).expect("valid");
//! let (mut archive, step) = Archive::open(settings, Stand, TimeMs(0), Epoch(1));
//! assert!(matches!(step.wishes[0].kind, WishKind::ReadJournals));
//! let step = archive.step(TimeMs(1), &Command::Merge(MergeInput::End));
//! assert!(archive.is_running());
//! assert!(matches!(step.events[0].kind, EventKind::Opened { .. }));
//! ```

//! ## Fixed when it compiles
//!
//! covers: REQ-TYPE-001
//!
//! An archive opens only from checked settings, never from a draft:
//!
//! ```compile_fail
//! struct Stand;
//! impl smriti_core::ChainHash for Stand {
//!     fn digest(&self, _: &[u8]) -> smriti_core::RecordHash { smriti_core::RecordHash([0; 32]) }
//! }
//! let draft = smriti_core::SettingsDraft::new(smriti_core::PlaceId([7; 16]));
//! let _ = smriti_core::Archive::open(draft, Stand, smriti_core::TimeMs(0), smriti_core::Epoch(1));
//! ```
//!
//! An object id is not a place id, and a moment is not a duration:
//!
//! ```compile_fail
//! let _: smriti_core::PlaceId = smriti_core::ObjectId([0; 32]);
//! ```
//!
//! ```compile_fail
//! let _: smriti_core::DurationMs = smriti_core::TimeMs(5);
//! ```

#![forbid(unsafe_code)]

mod archive;
mod base;
mod encoding;
mod journal;
mod ledger;
mod model;
mod plan;

pub use archive::machine::{Archive, MemoryUse};
pub use archive::state::WaitStats;
pub use base::fault::{InternalFault, ensure};
pub use base::hash::ChainHash;
pub use base::ids::{DomainId, ObjectId, PlaceId, RecordHash};
pub use base::units::{
    ByteCount, DurationMs, Epoch, PartsPerBillion, RecordNo, Seq, TimeMs, WishId,
};
pub use encoding::reader::{Decode, DecodeError, Decoder, decode_whole};
pub use encoding::writer::{ENCODING_VERSION, Encode, Encoder, fnv1a};
pub use ledger::count::{
    RemovalRule, is_fresh, repair_target, valid_count, valid_nodes, witnesses,
};
pub use ledger::governance::authorize::{
    LeftOutReason, RemovalAsk, authorize as authorize_removal, distinct_approvers,
};
pub use ledger::governance::book::{GovernanceBook, HoldInfo, HoldKey};
pub use ledger::governance::estate::{Effective, Estate, PolicyPicture, effective, gone, meets};
pub use ledger::governance::planner::{
    GovernError, GovernanceCommand, LeftOut, Plan, RecordSource, plan as plan_governance,
};
pub use ledger::governance::report::{
    DryRunReport, DueEntry, dry_run, due, finished_removal, removal_view_state,
};
pub use ledger::rank::{RepairRank, check_due, place_check_due, repair_rank};
pub use ledger::risk::{expected_loss, loss_chance, nines};
pub use ledger::spread::{RULE_AWAY, RULE_COPIES, RULE_MEDIA_KINDS, Spread, ThreeTwoOne, spread};
pub use model::answer::{WishAnswer, WishFailure};
pub use model::attributes::{
    Arrangement, DeviceGroup, MediaKind, Membership, PlaceAttributes, group_size_fits,
};
pub use model::command::{Candidate, Command, Decision, Incoming, MergeInput, PlaceChange};
pub use model::compare::{
    COMPARE_DEADLINE, COMPARE_PAGE_MAX, CompareEntry, CompareState, CompareTally, PULL_DEADLINE,
    PeerId, Presence, compare_entry,
};
pub use model::correction::{
    CORRECTION_WHO_BYTES_MAX, CORRECTION_WHY_BYTES_MAX, Correction, CorrectionProblem,
    SUPERSEDES_MAX,
};
pub use model::defaults;
pub use model::domain::{DomainDeclaration, DomainLevel, PlaceDeclaration};
pub use model::event::{Event, EventKind, Stop};
pub use model::fact::{CheckOutcome, Fact, ForeignDigest, foreign_fits};
pub use model::governance::certificate::{
    CERTIFICATE_DOMAIN, CertificateBody, DestroyedKey, LeftCopy, LeftReason, PersonOverride,
    RemovalAuthorization, RemovalCause, SignedCertificate,
};
pub use model::governance::fact::{GovernanceFact, HoldScope, RetentionSource};
pub use model::governance::limits::{APPROVERS_MAX, PLACES_MAX};
pub use model::governance::media::{DeclaredMedia, PlaceMedia};
pub use model::governance::object::{ObjectGovernance, ViewState};
pub use model::governance::policy::{
    COPY_WISHES_MAX, CopiesWanted, LeavePlace, PlacementRule, PlacementTarget, Policy,
    PolicyProblem, RULES_MAX,
};
pub use model::governance::selector::{
    LABEL_BYTES_MAX, LabelLookup, LabelSelector, LabelTerm, Labels, NoLabels, SELECTOR_TERMS_MAX,
    SelectorProblem,
};
pub use model::governance::settings::{
    GovernanceBound, GovernanceKey, GovernanceSettingProblem, GovernanceSettings, HOLDS_CEILING,
    PURGE_WAIT_DEFAULT, PURGE_WAIT_MAX,
};
pub use model::governance::words::{
    CalendarMs, HOLD_NAME_BYTES_MAX, HoldName, PERSON_BYTES_MAX, PersonId, REASON_BYTES_MAX,
    Reason, TextProblem,
};
pub use model::label::{
    Label, LabelChange, LabelProblem, changed_labels, check_change, check_key, check_label,
    label_value,
};
pub use model::object::{CopyRecord, CopyState, ObjectRecord};
pub use model::outcome::{Answer, Failure, Refused, WorkClass};
pub use model::places::{DeclarationProblem, PlaceTable};
pub use model::record::{JournalRecord, Link, RecordError, SealedRecord};
pub use model::settings::{Settings, SettingsDraft, SettingsProblem};
pub use model::step::Step;
pub use model::wish::{ScanOrder, Source, Wish, WishKind};

/// True when the index's scan in the check order should give this object: a copy at one of
/// `at_places` falls due for a check, or a removal was approved and waits. Both orders of
/// `ScanOrder` are computed by the index with the core's own functions.
#[must_use]
pub fn wants_check_scan(
    record: &ObjectRecord,
    table: &PlaceTable,
    (as_of, lead): (TimeMs, DurationMs),
    at_places: &[PlaceId],
) -> bool {
    let mut present = record.clone();
    present
        .copies
        .retain(|copy| at_places.contains(&copy.place));
    check_due(&present, table, as_of, lead).is_some() || !record.approvals.is_empty()
}

/// The repair rank of an object the index's scan in the repair order should give: below its
/// target, with a place among `at_places` that would raise its count and a verified copy
/// among them to copy from, or with no verified copy there but a missing copy, or a place with
/// no record of one, to check again.
/// None otherwise, so objects nothing can help are not fetched again and again.
#[must_use]
pub fn wants_repair_scan(
    record: &ObjectRecord,
    table: &PlaceTable,
    (level, target, as_of): (DomainLevel, u64, TimeMs),
    at_places: &[PlaceId],
) -> Option<RepairRank> {
    let rank = repair_rank(record, table, (level, target), as_of)?;
    let present = |place: PlaceId| at_places.contains(&place);
    let verified_here = |copy: &&CopyRecord| {
        present(copy.place) && matches!(copy.state, CopyState::Verified { .. })
    };
    let missing_here = |copy: &&CopyRecord| {
        present(copy.place) && matches!(copy.state, CopyState::Missing { .. } | CopyState::SetAside)
    };
    if !record.copies.iter().any(|copy| verified_here(&copy)) {
        let unrecorded = at_places
            .iter()
            .any(|place| record.copy_at(*place).is_none());
        let missing = record.copies.iter().any(|copy| missing_here(&copy));
        return (unrecorded || missing).then_some(rank);
    }
    let to = repair_target(record, table, (level, as_of), &present)?;
    let from = record
        .copies
        .iter()
        .filter(verified_here)
        .any(|copy| copy.place != to);
    from.then_some(rank)
}
