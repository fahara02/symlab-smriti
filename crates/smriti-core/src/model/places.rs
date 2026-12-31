//! The place table: the domain tree and the places a person declared, as the journal says. The
//! core keeps it in memory within its budgets; the index folds the same facts the same way.

use std::collections::BTreeMap;

use crate::base::ids::{DomainId, PlaceId};
use crate::encoding::reader::{Decode, DecodeError, Decoder};
use crate::encoding::writer::{Encode, Encoder};
use crate::model::attributes::{DeviceGroup, Membership, PlaceAttributes, group_size_fits};
use crate::model::domain::{DomainDeclaration, DomainLevel, PlaceDeclaration};
use crate::model::fact::Fact;

/// Why a declaration cannot be taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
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

/// The domain tree and the places, with the places' media and the disks grouped into devices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceTable {
    domains: BTreeMap<DomainId, DomainDeclaration>,
    places: BTreeMap<PlaceId, PlaceDeclaration>,
    attributes: BTreeMap<PlaceId, PlaceAttributes>,
    members: BTreeMap<DomainId, Membership>,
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

    /// Checks a place's medium and offline mark: the place must be declared.
    ///
    /// # Errors
    /// `WrongParent` for a place not declared.
    pub fn check_attributes(&self, attributes: &PlaceAttributes) -> Result<(), DeclarationProblem> {
        if self.places.contains_key(&attributes.place) {
            Ok(())
        } else {
            Err(DeclarationProblem::WrongParent)
        }
    }

    /// Checks a group of disks: `device` is a declared device that is not a disk of another
    /// group; every disk is a declared device at the same site, not `device`, not a group's
    /// device itself, and in no group yet; the disks are strictly increasing, at least one and
    /// at most `GROUP_DISKS_MAX`.
    ///
    /// # Errors
    /// The problem found.
    pub fn check_group(&self, group: &DeviceGroup) -> Result<(), DeclarationProblem> {
        let increasing = group
            .disks
            .windows(2)
            .all(|pair| pair.first() < pair.get(1));
        if !group_size_fits(group.disks.len()) || !increasing {
            return Err(DeclarationProblem::OutOfRange);
        }
        let site = self.device_site(group.device);
        if site.is_none() || self.members.contains_key(&group.device) {
            return Err(DeclarationProblem::WrongParent);
        }
        for disk in &group.disks {
            if self.members.contains_key(disk) {
                return Err(DeclarationProblem::AlreadyDeclared);
            }
            let heads_a_group = self.members.values().any(|member| member.device == *disk);
            if *disk == group.device || heads_a_group || self.device_site(*disk) != site {
                return Err(DeclarationProblem::WrongParent);
            }
        }
        Ok(())
    }

    /// The site of a declared device node; none for any other node.
    fn device_site(&self, node: DomainId) -> Option<DomainId> {
        let declared = self.domains.get(&node)?;
        (declared.level == DomainLevel::Device)
            .then_some(declared.parent)
            .flatten()
    }

    /// Takes a declaration fact. Others, and declarations that do not fit the tree, change
    /// nothing: the core checks before it records, and the fold stays total.
    pub fn apply(&mut self, fact: &Fact) {
        match fact {
            Fact::PlaceDescribed(attributes) => {
                if self.check_attributes(attributes).is_ok() {
                    let _earlier = self.attributes.insert(attributes.place, *attributes);
                }
            }
            Fact::DevicesGrouped(group) => self.group(group),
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
            | Fact::Governance(_)
            | Fact::Corrected(_)
            | Fact::CorrectionRevoked(_)
            | Fact::Labelled(_) => {}
        }
    }

    /// Joins the disks of a group that fits the table.
    fn group(&mut self, group: &DeviceGroup) {
        if self.check_group(group).is_err() {
            return;
        }
        for disk in &group.disks {
            let member = Membership {
                disk: *disk,
                device: group.device,
                arrangement: group.arrangement,
            };
            let _new = self.members.insert(*disk, member);
        }
    }

    /// The medium and offline mark of a place: unknown and not offline until declared.
    #[must_use]
    pub fn attributes(&self, place: PlaceId) -> PlaceAttributes {
        self.attributes
            .get(&place)
            .copied()
            .unwrap_or(PlaceAttributes::unknown(place))
    }

    /// The group a disk is part of, if any.
    #[must_use]
    pub fn membership(&self, disk: DomainId) -> Option<&Membership> {
        self.members.get(&disk)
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
    /// not declared, so unknown redundancy counts as none. A disk of a group answers the
    /// group's device: copies on several disks of one striped or mirrored set count once.
    #[must_use]
    pub fn node_at(&self, place: PlaceId, level: DomainLevel) -> Option<DomainId> {
        let volume = self.places.get(&place)?.volume;
        let disk = self.domains.get(&volume)?.parent?;
        match level {
            DomainLevel::Volume => Some(volume),
            DomainLevel::Device => Some(self.members.get(&disk).map_or(disk, |m| m.device)),
            DomainLevel::Site => self.domains.get(&disk)?.parent,
        }
    }

    /// True when the place sits under `node`: its volume, its device or its site. A disk of a
    /// group stands for the group's whole device, as counting does: a disk lost is judged as
    /// its device lost, the safe side for a striped set.
    #[must_use]
    pub fn is_under(&self, place: PlaceId, node: DomainId) -> bool {
        let node = self.members.get(&node).map_or(node, |member| member.device);
        [DomainLevel::Volume, DomainLevel::Device, DomainLevel::Site]
            .into_iter()
            .any(|level| self.node_at(place, level) == Some(node))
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
        let attributes: Vec<PlaceAttributes> = self.attributes.values().copied().collect();
        let members: Vec<Membership> = self.members.values().copied().collect();
        out.list(&domains);
        out.list(&places);
        out.list(&attributes);
        out.list(&members);
    }
}

impl Decode for PlaceTable {
    fn decode(input: &mut Decoder<'_>) -> Result<PlaceTable, DecodeError> {
        let domains = input.ordered_list(|node: &DomainDeclaration| node.node)?;
        let places = input.ordered_list(|place: &PlaceDeclaration| place.place)?;
        let attributes = input.ordered_list(|attributes: &PlaceAttributes| attributes.place)?;
        let members = input.ordered_list(|member: &Membership| member.disk)?;
        Ok(PlaceTable {
            domains: domains.into_iter().map(|node| (node.node, node)).collect(),
            places: places
                .into_iter()
                .map(|place| (place.place, place))
                .collect(),
            attributes: attributes
                .into_iter()
                .map(|attributes| (attributes.place, attributes))
                .collect(),
            members: members
                .into_iter()
                .map(|member| (member.disk, member))
                .collect(),
        })
    }
}
