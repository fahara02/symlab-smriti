//! Places coming and going, and a person's declarations of the domain tree and of places. A
//! declaration counts at once in this run and is journaled; a place that went away is away,
//! never missing; a holder that restarted makes its holds unknown, never expired.

use crate::archive::commands::can_record;
use crate::archive::state::{Expect, Owner};
use crate::archive::stepper::Stepper;
use crate::base::ids::PlaceId;
use crate::base::units::PartsPerBillion;
use crate::model::attributes::{DeviceGroup, PlaceAttributes};
use crate::model::command::PlaceChange;
use crate::model::defaults::CHECK_AGE_MAX_MS;
use crate::model::domain::{DomainDeclaration, PlaceDeclaration};
use crate::model::fact::Fact;
use crate::model::outcome::{Answer, Failure, Refused};
use crate::model::places::DeclarationProblem;
use crate::model::wish::WishKind;
use crate::plan::job::Action;

/// A place came or went.
pub fn change(st: &mut Stepper<'_>, change: PlaceChange) {
    if st.state.reading {
        st.answer(Answer::Refused(Refused::NotOpen));
        return;
    }
    let place = match change {
        PlaceChange::Attached { place, .. } | PlaceChange::Away { place } => place,
    };
    if st.state.places.place(place).is_none() {
        st.answer(Answer::Refused(Refused::UnknownPlace));
        return;
    }
    match change {
        PlaceChange::Attached { holder_boot, .. } => attached(st, place, holder_boot),
        PlaceChange::Away { .. } => {
            st.state.presence.entry(place).or_default().attached = false;
        }
    }
}

/// The place is reachable; a new boot number makes its holds unknown.
fn attached(st: &mut Stepper<'_>, place: PlaceId, holder_boot: u64) {
    let presence = st.state.presence.entry(place).or_default();
    let before = presence.boot;
    presence.attached = true;
    presence.boot = Some(holder_boot);
    let clean = !presence.cleaned;
    presence.cleaned = true;
    if before.is_some_and(|boot| boot != holder_boot) {
        st.failure(Failure::HoldUnknown { place });
        holds_unknown(st, place);
    }
    if clean {
        let keep = st.state.epoch;
        let _wish = st.wish(
            WishKind::CleanTemps { place, keep },
            Owner::Clean(place),
            Expect::Done,
        );
    }
}

/// Every hold `place` gave is unknown: the removals that counted on it ask again, and a
/// removal already asked for is forgotten.
pub fn holds_unknown(st: &mut Stepper<'_>, place: PlaceId) {
    let objects: Vec<_> = st.state.window.objects().collect();
    for object in objects {
        let Some(mut entry) = st.state.window.remove(object) else {
            continue;
        };
        if forget_holds_at(&mut entry, place) {
            if let Action::Remove { wish, .. } = entry.action {
                st.forget(wish);
                entry.action = Action::Idle;
            }
        }
        st.state.window.insert(object, entry);
    }
}

/// Drops the holds of `place` from the entry's removal; true when it had one there.
fn forget_holds_at(entry: &mut crate::plan::job::Entry, place: PlaceId) -> bool {
    let Some(job) = entry.removal.as_mut() else {
        return false;
    };
    let mut used = false;
    for witness in job
        .witnesses
        .iter_mut()
        .filter(|witness| witness.place == place)
    {
        witness.hold = None;
        witness.checked = false;
        used = true;
    }
    if used {
        job.rounds = job.rounds.saturating_add(1);
    }
    used
}

/// A person declares a node of the domain tree.
pub fn declare_domain(st: &mut Stepper<'_>, node: &DomainDeclaration) {
    if !can_record(st) {
        return;
    }
    let nodes_max = st.settings.values().domain_nodes_max;
    let checked = if node.shock_ppb_year > PartsPerBillion::CERTAIN {
        Err(DeclarationProblem::OutOfRange)
    } else {
        st.state.places.check_domain(node, nodes_max)
    };
    record_declaration(st, checked, Fact::DomainDeclared(*node));
}

/// A person declares a place.
pub fn declare_place(st: &mut Stepper<'_>, place: &PlaceDeclaration) {
    if !can_record(st) {
        return;
    }
    let lead = st.settings.values().check_lead_ms;
    let age = place.check_age_max.0;
    let in_range = CHECK_AGE_MAX_MS.allows(age)
        && age > lead
        && place.failure_ppb_year <= PartsPerBillion::CERTAIN
        && place.damage_ppb_year <= PartsPerBillion::CERTAIN;
    let checked = if in_range {
        st.state
            .places
            .check_place(place, st.settings.values().places_max)
    } else {
        Err(DeclarationProblem::OutOfRange)
    };
    if checked.is_ok() {
        let _known = st.state.presence.entry(place.place).or_default();
    }
    record_declaration(st, checked, Fact::PlaceDeclared(*place));
}

/// A person declares a place's medium and offline mark. The same as before changes nothing.
pub fn describe_place(st: &mut Stepper<'_>, attributes: &PlaceAttributes) {
    if !can_record(st) {
        return;
    }
    if st.state.places.place(attributes.place).is_none() {
        st.answer(Answer::Refused(Refused::UnknownPlace));
        return;
    }
    if st.state.places.attributes(attributes.place) == *attributes {
        st.answer(Answer::AlreadyHad);
        return;
    }
    let checked = st.state.places.check_attributes(attributes);
    record_declaration(st, checked, Fact::PlaceDescribed(*attributes));
}

/// A person declares that several disks form one device.
pub fn group_devices(st: &mut Stepper<'_>, group: &DeviceGroup) {
    if !can_record(st) {
        return;
    }
    let checked = st.state.places.check_group(group);
    record_declaration(st, checked, Fact::DevicesGrouped(group.clone()));
}

/// Applies and journals a checked declaration, or refuses it.
fn record_declaration(st: &mut Stepper<'_>, checked: Result<(), DeclarationProblem>, fact: Fact) {
    match checked {
        Ok(()) => {
            st.state.places.apply(&fact);
            st.fact(fact);
        }
        Err(problem) => st.answer(Answer::Refused(Refused::Declaration(problem))),
    }
}
