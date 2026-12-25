//! What a difference means: from the elements found on each side, the objects to pull, the
//! objects the other side lacks, the copies lost on one side, and the manifests that differ.
//! An object both sides know is never pulled because its manifest differs: same id, same bytes.

use smriti_core::{CompareEntry, CompareTally, ObjectId, Presence};

use crate::cell::Side;
use crate::peel::Found;

/// The meaning of a difference, from the asking side.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    /// Held there, unknown here: to pull. In id order.
    pub missing_here: Vec<ObjectId>,
    /// Held here, unknown there.
    pub missing_there: Vec<ObjectId>,
    /// Known on both sides, held there, with no verified copy here.
    pub lacking_here: Vec<ObjectId>,
    /// Known on both sides, held here, with no verified copy there.
    pub lacking_there: Vec<ObjectId>,
    /// Known on both sides with different manifests: for a person.
    pub manifests_differ: Vec<ObjectId>,
}

impl Difference {
    /// The core's tally of this difference.
    #[must_use]
    pub fn tally(&self) -> CompareTally {
        let count = |list: &Vec<ObjectId>| u64::try_from(list.len()).unwrap_or(u64::MAX);
        CompareTally {
            missing_here: count(&self.missing_here),
            missing_there: count(&self.missing_there),
            lacking_here: count(&self.lacking_here),
            lacking_there: count(&self.lacking_there),
            manifests_differ: count(&self.manifests_differ),
        }
    }
}

/// Sorts the elements found into their meaning.
#[must_use]
pub fn classify(found: &[Found]) -> Difference {
    let mut sorted = found.to_vec();
    sorted.sort();
    let mut out = Difference::default();
    let mut items = sorted.iter().peekable();
    while let Some(first) = items.next() {
        let object = first.entry.object;
        let second = items.next_if(|next| next.entry.object == object);
        let (here, there) = sides(first, second);
        place(&mut out, object, (here, there));
    }
    out
}

/// The entries of one object on each side.
fn sides(first: &Found, second: Option<&Found>) -> (Option<CompareEntry>, Option<CompareEntry>) {
    let mut here = None;
    let mut there = None;
    for found in core::iter::once(first).chain(second) {
        match found.side {
            Side::Here => here = Some(found.entry),
            Side::There => there = Some(found.entry),
        }
    }
    (here, there)
}

/// Puts one object where its two entries say.
fn place(
    out: &mut Difference,
    object: ObjectId,
    pair: (Option<CompareEntry>, Option<CompareEntry>),
) {
    let held = |entry: &CompareEntry| entry.state.presence == Presence::Held;
    let lacking = |entry: &CompareEntry| entry.state.presence == Presence::Lacking;
    match pair {
        (None, Some(there)) if held(&there) => out.missing_here.push(object),
        (Some(here), None) if held(&here) => out.missing_there.push(object),
        (Some(here), Some(there)) => {
            if here.state.manifest != there.state.manifest {
                out.manifests_differ.push(object);
            }
            if lacking(&here) && held(&there) {
                out.lacking_here.push(object);
            }
            if held(&here) && lacking(&there) {
                out.lacking_there.push(object);
            }
        }
        (None | Some(_), None | Some(_)) => {}
    }
}
