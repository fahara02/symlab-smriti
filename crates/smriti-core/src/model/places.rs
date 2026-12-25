//! The place table: the domain tree and the places a person declared, as the journal says. The
//! core keeps it in memory within its budgets; the index folds the same facts the same way.

use std::collections::BTreeMap;

use crate::base::ids::{DomainId, PlaceId};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::domain::{DomainDeclaration, DomainLevel, PlaceDeclaration};
use crate::model::fact::Fact;

/// Why a declaration cannot be taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeclarationProblem {
    /// The node or place is declared already; declarations never change.
    AlreadyDeclared,
    /// The parent is missing or of the wrong level (a site has none, a device has a site, a
    /// volume has a device; a place sits at a volume).
    WrongParent,
    /// The table is at its budget.
    TableFull,
    /// A number of the declaration is outside its range.
    OutOfRange,
}

/// The domain tree and the places.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceTable {
    domains: BTreeMap<DomainId, DomainDeclaration>,
    places: BTreeMap<PlaceId, PlaceDeclaration>,
}

impl PlaceTable {
    /// Checks a domain node against the table, with room for `nodes_max` nodes.
    ///
    /// # Errors
    /// The problem found.
    pub fn check_domain(
        &self,
        node: &DomainDeclaration,
        nodes_max: u64,
    ) -> Result<(), DeclarationProblem> {
        if self.domains.contains_key(&node.node) {
            return Err(DeclarationProblem::AlreadyDeclared);
        }
        if !fits(self.domains.len(), nodes_max) {
            return Err(DeclarationProblem::TableFull);
        }
        let parent_level = node
            .parent
            .and_then(|parent| self.domains.get(&parent))
            .map(|parent| parent.level);
        let right = match node.level {
            DomainLevel::Site => node.parent.is_none(),
            DomainLevel::Device => parent_level == Some(DomainLevel::Site),
            DomainLevel::Volume => parent_level == Some(DomainLevel::Device),
        };
        if right {
            Ok(())
        } else {
            Err(DeclarationProblem::WrongParent)
        }
    }

    /// Checks a place against the table, with room for `places_max` places.
    ///
    /// # Errors
    /// The problem found.
    pub fn check_place(
        &self,
        place: &PlaceDeclaration,
        places_max: u64,
    ) -> Result<(), DeclarationProblem> {
        if self.places.contains_key(&place.place) {
            return Err(DeclarationProblem::AlreadyDeclared);
        }
        if !fits(self.places.len(), places_max) {
            return Err(DeclarationProblem::TableFull);
        }
        let volume = self.domains.get(&place.volume).map(|node| node.level);
        if volume == Some(DomainLevel::Volume) {
            Ok(())
        } else {
            Err(DeclarationProblem::WrongParent)
        }
    }

    /// Takes a declaration fact. Others, and declarations that do not fit the tree, change
    /// nothing: the core checks before it records, and the fold stays total.
    pub fn apply(&mut self, fact: &Fact) {
        match fact {
            Fact::DomainDeclared(node) => {
                if self.check_domain(node, u64::MAX).is_ok() {
                    let _new = self.domains.insert(node.node, *node);
                }
            }
            Fact::PlaceDeclared(place) => {
                if self.check_place(place, u64::MAX).is_ok() {
                    let _new = self.places.insert(place.place, *place);
                }
            }
            Fact::Accepted { .. }
            | Fact::Stored { .. }
            | Fact::Checked { .. }
            | Fact::SetAside { .. }
            | Fact::Linked { .. }
            | Fact::Withdrawn { .. }
            | Fact::Held { .. }
            | Fact::Released { .. }
            | Fact::RemovalApproved { .. }
            | Fact::Witnessed { .. }
            | Fact::Removed { .. }
            | Fact::Governance(_) => {}
        }
    }

    /// A declared place.
    #[must_use]
    pub fn place(&self, place: PlaceId) -> Option<&PlaceDeclaration> {
        self.places.get(&place)
    }

    /// A declared node.
    #[must_use]
    pub fn domain(&self, node: DomainId) -> Option<&DomainDeclaration> {
        self.domains.get(&node)
    }

    /// Every place, by id.
    pub fn places(&self) -> impl Iterator<Item = &PlaceDeclaration> {
        self.places.values()
    }

    /// The number of places.
    #[must_use]
    pub fn place_count(&self) -> usize {
        self.places.len()
    }

    /// The node at `level` above the place: its volume, device or site; none when the path is
    /// not declared, so unknown redundancy counts as none.
    #[must_use]
    pub fn node_at(&self, place: PlaceId, level: DomainLevel) -> Option<DomainId> {
        let volume = self.places.get(&place)?.volume;
        let device = self.domains.get(&volume)?.parent?;
        match level {
            DomainLevel::Volume => Some(volume),
            DomainLevel::Device => Some(device),
            DomainLevel::Site => self.domains.get(&device)?.parent,
        }
    }
}

/// True while a table of `length` entries has room under `max`.
fn fits(length: usize, max: u64) -> bool {
    u64::try_from(length).is_ok_and(|length| length < max)
}

impl Encode for PlaceTable {
    fn encode(&self, out: &mut Encoder) {
        let domains: Vec<DomainDeclaration> = self.domains.values().copied().collect();
        let places: Vec<PlaceDeclaration> = self.places.values().copied().collect();
        out.list(&domains);
        out.list(&places);
    }
}

impl Decode for PlaceTable {
    fn decode(input: &mut Decoder<'_>) -> Result<PlaceTable, DecodeError> {
        let domains = input.ordered_list(|node: &DomainDeclaration| node.node)?;
        let places = input.ordered_list(|place: &PlaceDeclaration| place.place)?;
        Ok(PlaceTable {
            domains: domains.into_iter().map(|node| (node.node, node)).collect(),
            places: places
                .into_iter()
                .map(|place| (place.place, place))
                .collect(),
        })
    }
}
