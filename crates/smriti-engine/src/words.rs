//! Conflicts in words: each fact of a reading described with the object's name from its
//! manifest, and the plain-text form of a conflict.

use std::collections::BTreeMap;
use std::fmt;

use smriti_core::{CheckOutcome, Fact, ObjectId, PlaceId};
use smriti_layout::native::{self, ObjectState};
use smriti_store::{Place, to_hex};

use crate::conflicts::{Conflict, FactView, ReadingView};
use crate::decisions::{Choice, choice_name};
use crate::ids::layout_object;

/// Object names read from manifests, each object once.
#[derive(Default)]
pub(crate) struct Names {
    known: BTreeMap<ObjectId, Option<String>>,
}

impl Names {
    /// The name of `object` from its manifest at the first place that has one.
    pub fn of(&mut self, object: ObjectId, places: &[&dyn Place]) -> Option<String> {
        self.known
            .entry(object)
            .or_insert_with(|| {
                places.iter().find_map(|place| {
                    match native::read_object(*place, &layout_object(object)) {
                        Ok(ObjectState::Committed(manifest)) => {
                            manifest.names.first().cloned().or(Some(manifest.origin))
                        }
                        Ok(ObjectState::Unfinished | ObjectState::Absent) | Err(_) => None,
                    }
                })
            })
            .clone()
    }
}

/// One fact in words.
pub(crate) fn describe(fact: &Fact, places: &[&dyn Place], names: &mut Names) -> FactView {
    let (kind, place, detail) = kind_of(fact);
    let object = fact.object();
    let name = object.and_then(|object| names.of(object, places));
    let about = match (&name, object) {
        (Some(name), _) => format!(" of {name}"),
        (None, Some(object)) => format!(" of object {}", short(&object.0)),
        (None, None) => String::new(),
    };
    let at = place.map_or_else(String::new, |place| {
        format!(" at place {}", short(&place.0))
    });
    FactView {
        kind,
        object,
        name,
        place,
        words: format!("{kind}{about}{at}{detail}"),
    }
}

/// A fact's kind in words, the place it names, and any detail.
fn kind_of(fact: &Fact) -> (&'static str, Option<PlaceId>, String) {
    match fact {
        Fact::DomainDeclared(node) => ("domain declared", None, format!(" (node {})", node.node.0)),
        Fact::PlaceDeclared(place) => ("place declared", Some(place.place), String::new()),
        Fact::PlaceDescribed(attributes) => {
            ("place described", Some(attributes.place), String::new())
        }
        Fact::DevicesGrouped(_) => ("devices grouped", None, String::new()),
        Fact::Labelled(change) => (
            "labels changed",
            None,
            format!(": {} set, {} unset", change.set.len(), change.unset.len()),
        ),
        Fact::Accepted { .. } => ("accepted", None, String::new()),
        Fact::Governance(_) => ("governance decision", None, String::new()),
        Fact::Stored { place, .. } => ("copy stored", Some(*place), String::new()),
        Fact::Checked { place, outcome, .. } => (
            "check outcome",
            Some(*place),
            format!(": {}", outcome_word(*outcome)),
        ),
        Fact::SetAside { place, .. } => ("damaged copy set aside", Some(*place), String::new()),
        Fact::Linked { derived_from, .. } => (
            "correction of origin",
            None,
            derived_from.map_or_else(
                || ": no origin".to_owned(),
                |origin| format!(": from {}", short(&origin.0)),
            ),
        ),
        Fact::Withdrawn { .. } => ("withdrawal", None, String::new()),
        Fact::Held { .. } => ("hold", None, String::new()),
        Fact::Released { .. } => ("release of a hold", None, String::new()),
        Fact::RemovalApproved { place, .. } => ("removal approved", Some(*place), String::new()),
        Fact::Witnessed { witness, .. } => ("witness of a removal", Some(*witness), String::new()),
        Fact::Removed { place, .. } => ("removal", Some(*place), String::new()),
        Fact::Corrected(fix) => ("superseded", None, format!(": by {}", short(&fix.by.0))),
        Fact::CorrectionRevoked(fix) => ("reinstated", None, format!(": was {}", short(&fix.by.0))),
    }
}

/// A check's outcome in a word.
const fn outcome_word(outcome: CheckOutcome) -> &'static str {
    match outcome {
        CheckOutcome::Intact => "intact",
        CheckOutcome::Damaged => "damaged",
        CheckOutcome::Missing => "missing",
    }
}

/// The first 8 hex digits of an id.
pub(crate) fn short(bytes: &[u8]) -> String {
    let hex = to_hex(bytes);
    hex.get(..8).unwrap_or(&hex).to_owned()
}

impl fmt::Display for Conflict {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            out,
            "conflict {} ({:?}): {}",
            self.id,
            self.kind,
            self.kind.words()
        )?;
        writeln!(
            out,
            "  record {} of writer {}",
            self.number,
            short(&self.writer.0)
        )?;
        let number_or_none = |number: Option<u64>| {
            number.map_or_else(|| "none".to_owned(), |number| number.to_string())
        };
        let (before, after) = (number_or_none(self.before), number_or_none(self.after));
        writeln!(
            out,
            "  writer's record before: {before}; next: {after}; waiting behind it: {}",
            self.held
        )?;
        self.decision_and_choices(out)?;
        for reading in &self.readings {
            reading.fmt(out)?;
        }
        Ok(())
    }
}

impl Conflict {
    /// The decision so far, the choices and the recommended one, in words.
    fn decision_and_choices(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(decision) = &self.decision {
            let name = choice_name(decision.choice);
            writeln!(
                out,
                "  decided: {name} by {} ({})",
                decision.by, decision.note
            )?;
        }
        let choices: Vec<&str> = self
            .kind
            .choices()
            .iter()
            .map(|choice| choice_name(*choice))
            .collect();
        let recommended = recommended_words(&self.recommended);
        writeln!(
            out,
            "  choices: {}; recommended: {recommended}",
            choices.join(", ")
        )
    }
}

impl fmt::Display for ReadingView {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sound = if self.sound { "sound" } else { "NOT sound" };
        let at = self
            .written_at
            .map_or_else(|| "?".to_owned(), |at| at.0.to_string());
        writeln!(
            out,
            "  reading at place {}: {sound}, {} bytes, sha256 {}, written at {at} ms",
            short(&self.place.0),
            self.size,
            short(&self.sha256)
        )?;
        for fact in &self.facts {
            writeln!(out, "    - {}", fact.words)?;
        }
        Ok(())
    }
}

/// A recommended choice in words.
fn recommended_words(choice: &Choice) -> String {
    match choice {
        Choice::KeepReading(place) => format!("keep-reading {}", short(&place.0)),
        Choice::KeepBoth
        | Choice::ResumeAsNewWriter
        | Choice::Defer
        | Choice::RestoreFromPlace(_) => choice_name(choice.kind()).to_owned(),
    }
}
