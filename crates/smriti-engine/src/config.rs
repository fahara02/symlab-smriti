//! What an engine is opened with: its home folder, the core's settings, and its places.

use std::path::PathBuf;

use smriti_core::{
    DomainDeclaration, DomainId, DomainLevel, DurationMs, PartsPerBillion, PlaceDeclaration,
    PlaceId, SettingsDraft,
};
use smriti_store::ArchiveId;

/// A month of 30 days, the default longest time between two checks of a copy.
const CHECK_AGE_DEFAULT_MS: u64 = 2_592_000_000;
/// Default yearly rates, in parts per billion: shown in the loss-risk number, steering nothing.
const SHOCK_PPB_YEAR: u64 = 1_000_000;
const FAILURE_PPB_YEAR: u64 = 20_000_000;
const DAMAGE_PPB_YEAR: u64 = 5_000_000;
/// Four years of 365.25 days: the default age at which a removable volume should be copied to
/// a fresh disk.
pub const RENEWAL_AGE_DEFAULT_MS: u64 = 126_230_400_000;

/// What makes a place a removable volume: a disk carried away and brought back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeSpec {
    /// The archive the engine keeps; written on every volume it labels, and the archive a
    /// mounted volume must name to be recognised as ours. The same for every volume of one
    /// engine.
    pub archive: ArchiveId,
    /// How long the media is declared to last, in days, written on the label when the volume
    /// is first labelled; none when nobody declared it.
    pub media_life_days: Option<u32>,
    /// The age (from the label's first-written time) past which a renewal warning is given, so
    /// a person copies the volume to a fresh disk. Default four years.
    pub renewal_age_ms: u64,
}

impl VolumeSpec {
    /// A volume of `archive` with no declared media life and the default renewal age.
    pub fn new(archive: ArchiveId) -> VolumeSpec {
        VolumeSpec {
            archive,
            media_life_days: None,
            renewal_age_ms: RENEWAL_AGE_DEFAULT_MS,
        }
    }
}

/// One folder place and where it sits in the tree of what fails together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceSpec {
    /// The folder. Made a place with `id` if it is not one yet.
    pub root: PathBuf,
    /// The UUID written on the place.
    pub id: PlaceId,
    /// Its site, device and volume nodes, as a person declared them.
    pub nodes: (DomainId, DomainId, DomainId),
    /// Whether the place grants holds (a folder place does while the engine runs).
    pub can_hold: bool,
    /// Whether removal from it is never automatic.
    pub offline_only: bool,
    /// The longest time between two checks of a copy there.
    pub check_age_ms: u64,
    /// Some for a removable volume: it is opened when the host says it is mounted, not at
    /// start, is offline-only and grants no holds.
    pub volume: Option<VolumeSpec>,
}

impl PlaceSpec {
    /// A place that holds, is not offline-only, and wants a check every 30 days.
    pub fn new(root: PathBuf, id: PlaceId, nodes: (DomainId, DomainId, DomainId)) -> PlaceSpec {
        PlaceSpec {
            root,
            id,
            nodes,
            can_hold: true,
            offline_only: false,
            check_age_ms: CHECK_AGE_DEFAULT_MS,
            volume: None,
        }
    }

    /// A removable volume, usually mounted at `root`: offline-only, granting no holds (it may
    /// be pulled out at any moment), with a check every 30 days.
    pub fn removable(
        root: PathBuf,
        id: PlaceId,
        nodes: (DomainId, DomainId, DomainId),
        volume: VolumeSpec,
    ) -> PlaceSpec {
        PlaceSpec {
            can_hold: false,
            offline_only: true,
            volume: Some(volume),
            ..PlaceSpec::new(root, id, nodes)
        }
    }

    /// The declarations of its site, device and volume, parents first.
    pub fn domain_declarations(&self) -> [DomainDeclaration; 3] {
        let (site, device, volume) = self.nodes;
        let node = |node, level, parent| DomainDeclaration {
            node,
            level,
            parent,
            shock_ppb_year: PartsPerBillion(SHOCK_PPB_YEAR),
        };
        [
            node(site, DomainLevel::Site, None),
            node(device, DomainLevel::Device, Some(site)),
            node(volume, DomainLevel::Volume, Some(device)),
        ]
    }

    /// The declaration of the place itself.
    pub fn place_declaration(&self) -> PlaceDeclaration {
        PlaceDeclaration {
            place: self.id,
            volume: self.nodes.2,
            can_hold: self.can_hold && self.volume.is_none(),
            offline_only: self.offline_only || self.volume.is_some(),
            check_age_max: DurationMs(self.check_age_ms),
            failure_ppb_year: PartsPerBillion(FAILURE_PPB_YEAR),
            damage_ppb_year: PartsPerBillion(DAMAGE_PPB_YEAR),
        }
    }
}

/// What an engine is opened with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineConfig {
    /// The engine's own folder: the run counter and the index file.
    pub home: PathBuf,
    /// The core's settings; `writer` is the engine's own UUID.
    pub settings: SettingsDraft,
    /// The places, each opened (or made) at start.
    pub places: Vec<PlaceSpec>,
}
