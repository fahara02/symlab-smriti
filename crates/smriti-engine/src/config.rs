//! What an engine is opened with: its home folder, the core's settings, and its places.

use std::path::PathBuf;

use smriti_core::{
    DomainDeclaration, DomainId, DomainLevel, DurationMs, MediaKind, PartsPerBillion,
    PlaceAttributes, PlaceDeclaration, PlaceId, SettingsDraft,
};
use smriti_store::ArchiveId;

use crate::s3::{S3Refusal, S3Spec};

/// A month of 30 days, the default longest time between two checks of a copy.
const CHECK_AGE_DEFAULT_MS: u64 = 2_592_000_000;
/// Default yearly rates, in parts per billion: shown in the loss-risk number, steering nothing.
const SHOCK_PPB_YEAR: u64 = 1_000_000;
const FAILURE_PPB_YEAR: u64 = 20_000_000;
const DAMAGE_PPB_YEAR: u64 = 5_000_000;
/// What makes a place a removable volume: a disk carried away and brought back. Its renewal age,
/// media life and the rest are the engine's volume settings (`VolumeSettings`), changed at run
/// time by recorded changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeSpec {
    /// The archive the engine keeps; written on every volume it labels, and the archive a
    /// mounted volume must name to be recognised as ours. The same for every volume of one
    /// engine.
    pub archive: ArchiveId,
}

impl VolumeSpec {
    /// A volume of `archive`.
    pub fn new(archive: ArchiveId) -> VolumeSpec {
        VolumeSpec { archive }
    }
}

/// One place (a folder, a removable volume or an S3-compatible bucket) and where it sits in
/// the tree of what fails together.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PlaceSpec {
    /// The folder. Made a place with `id` if it is not one yet. For an S3 place, a local folder
    /// for the spool its creates stream from (sealed bytes only); never a copy.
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
    /// The kind of medium the place keeps its copies on; unknown counts as no kind.
    pub media: MediaKind,
    /// Whether the place is kept offline: a copy there is the offline copy of 3-2-1.
    pub offline: bool,
    /// Some for a removable volume: it is opened when the host says it is mounted, not at
    /// start, is offline-only and grants no holds.
    pub volume: Option<VolumeSpec>,
    /// Some to seal every file written to the place (encryption at rest) with per-object data
    /// keys kept in this home, wrapped by tenants' keys (the engine uses its own home). The
    /// place then holds ciphertext only.
    pub tenant_keys: Option<PathBuf>,
    /// The place's own key from before per-object keys (format 1), in a file outside the place:
    /// copies sealed with it are still read; new files are sealed with the home's data keys.
    pub seal_key: Option<PathBuf>,
    /// The escrow bundle of the seal key, outside the place: a sealed place without one, or
    /// with one of another key, is refused at opening (`escrow_missing`, `escrow_mismatch`).
    pub seal_escrow: Option<PathBuf>,
    /// Some for an S3-compatible place: the bucket, which then holds the copies. It must be
    /// sealed (`seal_key` and `seal_escrow`), or it is refused ([`crate::S3Refusal`]).
    pub s3: Option<S3Spec>,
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
            media: MediaKind::Unknown,
            offline: false,
            volume: None,
            tenant_keys: None,
            seal_key: None,
            seal_escrow: None,
            s3: None,
        }
    }

    /// A removable volume, usually mounted at `root`: offline-only, granting no holds (it may
    /// be pulled out at any moment), kept offline, with a check every 30 days.
    pub fn removable(
        root: PathBuf,
        id: PlaceId,
        nodes: (DomainId, DomainId, DomainId),
        volume: VolumeSpec,
    ) -> PlaceSpec {
        PlaceSpec {
            can_hold: false,
            offline_only: true,
            offline: true,
            volume: Some(volume),
            ..PlaceSpec::new(root, id, nodes)
        }
    }

    /// The same place with its files sealed by per-object data keys kept in `home`.
    #[must_use]
    pub fn with_tenant_keys(mut self, home: PathBuf) -> PlaceSpec {
        self.tenant_keys = Some(home);
        self
    }

    /// The same place, its copies of format 1 read with the key in this file.
    #[must_use]
    pub fn with_seal_key(mut self, path: PathBuf) -> PlaceSpec {
        self.seal_key = Some(path);
        self
    }

    /// The same place with the escrow bundle of its seal key named.
    #[must_use]
    pub fn with_seal_escrow(mut self, path: PathBuf) -> PlaceSpec {
        self.seal_escrow = Some(path);
        self
    }

    /// The same place kept in an S3-compatible bucket, its spool in `root`.
    #[must_use]
    pub fn with_s3(mut self, s3: S3Spec) -> PlaceSpec {
        self.s3 = Some(s3);
        self
    }

    /// The S3 rules for this place, checked without sending anything or reading the
    /// environment: none for a place that is not an S3 place; an S3 place must name its seal
    /// key and escrow bundle, may not be removable, and needs a loopback `http://` endpoint, a
    /// bucket name and variable names (not keys).
    pub fn check_s3(&self) -> Result<(), S3Refusal> {
        crate::s3::check_place(self)
    }

    /// The same place with its medium and offline mark declared.
    #[must_use]
    pub fn with_media(mut self, media: MediaKind, offline: bool) -> PlaceSpec {
        self.media = media;
        self.offline = offline;
        self
    }

    /// The declaration of the place's medium and offline mark.
    pub fn place_attributes(&self) -> PlaceAttributes {
        PlaceAttributes {
            place: self.id,
            media: self.media,
            offline: self.offline,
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
#[non_exhaustive]
pub struct EngineConfig {
    /// The engine's own folder: the run counter and the index file.
    pub home: PathBuf,
    /// The core's settings; `writer` is the engine's own UUID.
    pub settings: SettingsDraft,
    /// The places, each opened (or made) at start.
    pub places: Vec<PlaceSpec>,
}

impl EngineConfig {
    /// An engine with its home folder, the core's settings and its places.
    pub fn new(home: PathBuf, settings: SettingsDraft, places: Vec<PlaceSpec>) -> EngineConfig {
        EngineConfig {
            home,
            settings,
            places,
        }
    }
}
