//! Every way the journals of two places can disagree, as a closed list, and for each the
//! choices that lead forward and the one recommended. The core's merge stops for exactly two
//! reasons (`Stop::Conflict`, `Stop::Gap`); [`possible_kinds`] maps each to the kinds it can
//! be, with no wildcard, so a new stop cannot compile without its kinds. A stop of readings
//! that differ is told apart by what differs, fact by fact, again with no wildcard.
//!
//! What is not a conflict, by the merge's rule: an older disk's shorter journal (a prefix: the
//! newest wins, and the engine ships the missing records). A torn or damaged last record that
//! nothing depends on is left out without a stop, but it is listed ([`ConflictKind::DamagedTail`])
//! because its facts are lost; the same record at some places and not others is not a conflict.

use std::collections::BTreeSet;

use smriti_core::{Fact, ObjectId, Stop};

/// One way two journals disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ConflictKind {
    /// Sound readings differ only by a person's decisions that can all stand: links of
    /// different objects, withdrawals, holds, releases, approved removals.
    CorrectionsDiffer,
    /// Sound readings correct the origin of the same object differently.
    CorrectionAgainstCorrection,
    /// One reading withdraws an object that another links.
    WithdrawalAgainstLink,
    /// One reading records a removal (or its witness) that another does not.
    RemovalAgainstOther,
    /// Sound readings differ in what machines saw (copies stored, checks, acceptances, moments)
    /// or in declarations and labels, which cannot be given again as a person's decision.
    ObservationsDiffer,
    /// The places agree on the record, but it does not follow its writer's record before it:
    /// two engines wrote under one writer id.
    ChainBreak,
    /// A record is missing at every place, and its writer's later records depend on it.
    Gap,
    /// A record is at some places, but no reading of it is sound, and later records depend on it.
    DamagedEverywhere,
    /// A record is at some places, but no reading of it is sound, and no sound later record
    /// depends on it: the merge leaves it out without stopping, so its facts are lost unless a
    /// copy is restored. The engine sets the damaged file aside when it writes that number again.
    DamagedTail,
    /// One place's reading is damaged (not sound) while others are sound and agree. The merge
    /// leaves it out and does not stop; repairing it keeps the journal whole at every place.
    DamagedReading,
}

/// A choice, without its data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChoiceKind {
    /// Keep one place's sound reading; set the others aside, kept.
    KeepReading,
    /// Keep the earliest reading and give the others' corrections again, in order.
    KeepBoth,
    /// Set the record and its writer's later records aside, kept; write under a new writer.
    ResumeAsNewWriter,
    /// Change nothing on disk; leave the record and its writer's later records out of the
    /// merge until decided; write under a new writer meanwhile.
    Defer,
    /// Copy a sound reading of the record from another place's folder (an old disk, a copy).
    RestoreFromPlace,
}

impl ConflictKind {
    /// Every kind.
    pub const ALL: [ConflictKind; 10] = [
        ConflictKind::CorrectionsDiffer,
        ConflictKind::CorrectionAgainstCorrection,
        ConflictKind::WithdrawalAgainstLink,
        ConflictKind::RemovalAgainstOther,
        ConflictKind::ObservationsDiffer,
        ConflictKind::ChainBreak,
        ConflictKind::Gap,
        ConflictKind::DamagedEverywhere,
        ConflictKind::DamagedTail,
        ConflictKind::DamagedReading,
    ];

    /// The choices that lead forward from this kind, the recommended one first.
    pub fn choices(self) -> &'static [ChoiceKind] {
        use ChoiceKind::{Defer, KeepBoth, KeepReading, RestoreFromPlace, ResumeAsNewWriter};
        match self {
            ConflictKind::CorrectionsDiffer
            | ConflictKind::CorrectionAgainstCorrection
            | ConflictKind::WithdrawalAgainstLink => {
                &[KeepBoth, KeepReading, ResumeAsNewWriter, Defer]
            }
            ConflictKind::RemovalAgainstOther | ConflictKind::ObservationsDiffer => {
                &[KeepReading, ResumeAsNewWriter, Defer]
            }
            ConflictKind::ChainBreak => &[ResumeAsNewWriter, Defer],
            ConflictKind::Gap | ConflictKind::DamagedEverywhere | ConflictKind::DamagedTail => {
                &[ResumeAsNewWriter, RestoreFromPlace, Defer]
            }
            ConflictKind::DamagedReading => &[KeepReading, Defer],
        }
    }

    /// The choice recommended: the first of [`ConflictKind::choices`].
    pub fn recommended(self) -> ChoiceKind {
        self.choices().first().copied().unwrap_or(ChoiceKind::Defer)
    }

    /// True when the core's merge stops on it, so the engine cannot open until it is decided
    /// (or deferred).
    pub fn blocks_opening(self) -> bool {
        match self {
            ConflictKind::DamagedReading | ConflictKind::DamagedTail => false,
            ConflictKind::CorrectionsDiffer
            | ConflictKind::CorrectionAgainstCorrection
            | ConflictKind::WithdrawalAgainstLink
            | ConflictKind::RemovalAgainstOther
            | ConflictKind::ObservationsDiffer
            | ConflictKind::ChainBreak
            | ConflictKind::Gap
            | ConflictKind::DamagedEverywhere => true,
        }
    }

    /// The kind in plain words.
    pub fn words(self) -> &'static str {
        match self {
            ConflictKind::CorrectionsDiffer => {
                "the readings differ only by corrections that can all stand"
            }
            ConflictKind::CorrectionAgainstCorrection => {
                "two corrections of the same object's origin disagree"
            }
            ConflictKind::WithdrawalAgainstLink => "one reading withdraws an object another links",
            ConflictKind::RemovalAgainstOther => "one reading records a removal the other does not",
            ConflictKind::ObservationsDiffer => "the readings differ in what was stored or checked",
            ConflictKind::ChainBreak => "the record does not follow its writer's previous record",
            ConflictKind::Gap => "a record is missing at every place",
            ConflictKind::DamagedEverywhere => "every reading of a record is damaged",
            ConflictKind::DamagedTail => "every reading of the writer's last record is damaged",
            ConflictKind::DamagedReading => "one place's reading is damaged; the others agree",
        }
    }
}

/// The kinds a stop of the core's merge can be. A new kind of stop does not compile until it
/// is listed here.
pub fn possible_kinds(stop: &Stop) -> &'static [ConflictKind] {
    match stop {
        Stop::Conflict { .. } => &[
            ConflictKind::CorrectionsDiffer,
            ConflictKind::CorrectionAgainstCorrection,
            ConflictKind::WithdrawalAgainstLink,
            ConflictKind::RemovalAgainstOther,
            ConflictKind::ObservationsDiffer,
            ConflictKind::ChainBreak,
        ],
        Stop::Gap { .. } => &[ConflictKind::Gap, ConflictKind::DamagedEverywhere],
    }
}

/// What one fact is, for telling readings apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nature {
    /// A person's decision that can be given again.
    Correction,
    /// A removal or its witness.
    Removal,
    /// What a machine saw or did.
    Observation,
}

fn nature(fact: &Fact) -> Nature {
    match fact {
        Fact::Linked { .. }
        | Fact::Withdrawn { .. }
        | Fact::Held { .. }
        | Fact::Released { .. }
        | Fact::RemovalApproved { .. }
        | Fact::Governance(_)
        | Fact::Corrected(_)
        | Fact::CorrectionRevoked(_) => Nature::Correction,
        Fact::Removed { .. } | Fact::Witnessed { .. } => Nature::Removal,
        Fact::DomainDeclared(_)
        | Fact::PlaceDeclared(_)
        | Fact::PlaceDescribed(_)
        | Fact::DevicesGrouped(_)
        | Fact::Labelled(_)
        | Fact::Accepted { .. }
        | Fact::Stored { .. }
        | Fact::Checked { .. }
        | Fact::SetAside { .. } => Nature::Observation,
    }
}

/// The kind of a disagreement between sound readings, from the facts in which they differ.
pub fn kind_of_difference(readings: &[&[Fact]]) -> ConflictKind {
    let mut differing: Vec<&Fact> = Vec::new();
    for facts in readings {
        for fact in *facts {
            let everywhere = readings.iter().all(|other| other.contains(fact));
            if !everywhere && !differing.contains(&fact) {
                differing.push(fact);
            }
        }
    }
    let natures: Vec<Nature> = differing.iter().map(|fact| nature(fact)).collect();
    if natures.contains(&Nature::Removal) {
        return ConflictKind::RemovalAgainstOther;
    }
    if natures.contains(&Nature::Observation) || differing.is_empty() {
        return ConflictKind::ObservationsDiffer;
    }
    corrections_kind(&differing)
}

/// The kind of a disagreement made only of corrections.
fn corrections_kind(differing: &[&Fact]) -> ConflictKind {
    let mut linked: Vec<ObjectId> = Vec::new();
    let mut withdrawn: BTreeSet<ObjectId> = BTreeSet::new();
    for fact in differing {
        match fact {
            Fact::Linked { object, .. } => linked.push(*object),
            Fact::Withdrawn { object } => {
                let _new = withdrawn.insert(*object);
            }
            Fact::Held { .. }
            | Fact::Released { .. }
            | Fact::RemovalApproved { .. }
            | Fact::DomainDeclared(_)
            | Fact::PlaceDeclared(_)
            | Fact::PlaceDescribed(_)
            | Fact::DevicesGrouped(_)
            | Fact::Labelled(_)
            | Fact::Accepted { .. }
            | Fact::Stored { .. }
            | Fact::Checked { .. }
            | Fact::SetAside { .. }
            | Fact::Removed { .. }
            | Fact::Witnessed { .. }
            | Fact::Governance(_)
            | Fact::Corrected(_)
            | Fact::CorrectionRevoked(_) => {}
        }
    }
    let distinct: BTreeSet<ObjectId> = linked.iter().copied().collect();
    if distinct.len() < linked.len() {
        return ConflictKind::CorrectionAgainstCorrection;
    }
    if linked.iter().any(|object| withdrawn.contains(object)) {
        return ConflictKind::WithdrawalAgainstLink;
    }
    ConflictKind::CorrectionsDiffer
}
