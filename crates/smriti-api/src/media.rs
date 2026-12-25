//! The worker's commands about media and corrections: a place's medium, disks that form one
//! device, removable volumes attached and detached, and one object superseding another.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::{
    Arrangement, Correction, DeviceGroup, DomainId, MediaKind, PlaceAttributes, PlaceId,
};
use smriti_store::Recognition;

use crate::changes::{object_field, reason_field};
use crate::error::ApiError;
use crate::fetch::path_is_valid;
use crate::ids::{object_text, place_text};
use crate::reads::{known_record, parse};
use crate::worker::{Meta, Worker, taken};

#[derive(Deserialize)]
struct DescribeBody {
    place: String,
    media_kind: String,
    offline: bool,
}

#[derive(Deserialize)]
struct GroupBody {
    group: u32,
    disks: Vec<u32>,
    arrangement: String,
}

#[derive(Deserialize)]
struct VolumePathBody {
    path: String,
}

#[derive(Deserialize)]
struct VolumeBody {
    place: String,
}

#[derive(Deserialize)]
struct CorrectionBody {
    retired: String,
    by: String,
    person: String,
    reason: String,
}

/// The medium named in the API.
fn media_kind(text: &str) -> Result<MediaKind, ApiError> {
    Ok(match text {
        "unknown" => MediaKind::Unknown,
        "spinning_disk" => MediaKind::SpinningDisk,
        "solid_state" => MediaKind::SolidState,
        "tape" => MediaKind::Tape,
        "optical_disc" => MediaKind::OpticalDisc,
        "object_store" => MediaKind::ObjectStore,
        "removable_disk" => MediaKind::RemovableDisk,
        _ => return Err(ApiError::field("media_kind", "unknown medium")),
    })
}

/// The arrangement named in the API.
fn arrangement(text: &str) -> Result<Arrangement, ApiError> {
    Ok(match text {
        "striped" => Arrangement::Striped,
        "mirrored" => Arrangement::Mirrored,
        "parity" => Arrangement::Parity,
        "spanned" => Arrangement::Spanned,
        _ => return Err(ApiError::field("arrangement", "unknown arrangement")),
    })
}

impl Worker {
    pub(crate) fn describe_place(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: DescribeBody = parse(body)?;
        let place = self.known_place(&body.place)?;
        let attributes = PlaceAttributes {
            place,
            media: media_kind(&body.media_kind)?,
            offline: body.offline,
        };
        let engine = self.engine_for_change()?;
        let changed = engine.archive().places().attributes(place) != attributes;
        let answer = self.with_engine(|engine| engine.describe_place(attributes))?;
        taken(answer)?;
        let data = json!({ "place": place_text(place), "media_kind": body.media_kind,
            "offline": body.offline });
        let _seq = self.emit("place.described", data, Some(meta))?;
        Ok(json!({ "place": place_text(place), "changed": changed }))
    }

    pub(crate) fn group_devices(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: GroupBody = parse(body)?;
        let mut disks: Vec<DomainId> = body.disks.iter().copied().map(DomainId).collect();
        disks.sort_unstable();
        disks.dedup();
        let group = DeviceGroup {
            device: DomainId(body.group),
            arrangement: arrangement(&body.arrangement)?,
            disks,
        };
        let _open = self.engine_for_change()?;
        let answer = self.with_engine(|engine| engine.group_devices(group))?;
        taken(answer)?;
        let data = json!({ "group": body.group, "disks": body.disks,
            "arrangement": body.arrangement });
        let _seq = self.emit("devices.grouped", data, Some(meta))?;
        Ok(json!({ "group": body.group, "changed": true }))
    }

    pub(crate) fn attach_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: VolumePathBody = parse(body)?;
        let path = PathBuf::from(&body.path);
        if !path_is_valid(&path) {
            return Err(ApiError::field("path", "an absolute path is needed"));
        }
        let _open = self.engine_for_change()?;
        let recognition = self.with_engine(|engine| engine.attach_volume(&path))?;
        let (place, recognized, attached) = match &recognition {
            Recognition::Ours { label } | Recognition::OursWithDifferences { label, .. } => {
                (Some(PlaceId(label.volume.0)), true, true)
            }
            Recognition::OtherArchive { label } => (Some(PlaceId(label.volume.0)), false, false),
            Recognition::Unknown => (None, false, false),
        };
        if let (Some(place), true) = (place, attached)
            && !self.attached.contains(&place)
        {
            self.attached.push(place);
        }
        let differences = matches!(recognition, Recognition::OursWithDifferences { .. });
        let place = place.map(place_text);
        let data = json!({ "place": place, "recognized": recognized, "attached": attached,
            "differences": differences });
        let _seq = self.emit("volume.attached", data.clone(), Some(meta))?;
        Ok(data)
    }

    pub(crate) fn detach_volume(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: VolumeBody = parse(body)?;
        let place = self.known_place(&body.place)?;
        let _open = self.engine_for_change()?;
        self.with_engine(|engine| engine.detach_volume(place))?;
        self.attached.retain(|known| *known != place);
        let data = json!({ "place": place_text(place), "attached": false,
            "safe_to_unplug": true });
        let _seq = self.emit("volume.detached", data.clone(), Some(meta))?;
        Ok(data)
    }

    /// A correction, or with `revoke` the revocation of the one that stands.
    pub(crate) fn correct(
        &mut self,
        body: Value,
        meta: &Meta,
        revoke: bool,
    ) -> Result<Value, ApiError> {
        let body: CorrectionBody = parse(body)?;
        reason_field(&body.reason)?;
        if body.person.is_empty() {
            return Err(ApiError::field("person", "required"));
        }
        let retired = object_field(&body.retired, "retired")?;
        let by = object_field(&body.by, "by")?;
        let engine = self.engine_for_change()?;
        let _retired = known_record(engine, retired)?;
        let _by = known_record(self.engine_for_change()?, by)?;
        let correction = Correction {
            retired,
            by,
            who: body.person.clone(),
            why: body.reason.clone(),
        };
        let answer = if revoke {
            self.with_engine(|engine| engine.revoke_correction(correction))?
        } else {
            self.with_engine(|engine| engine.correct(correction))?
        };
        taken(answer)?;
        let data = json!({ "retired": object_text(retired), "by": object_text(by),
            "person": body.person, "reason": body.reason });
        let kind = if revoke {
            "correction.revoked"
        } else {
            "object.corrected"
        };
        let _seq = self.emit(kind, data.clone(), Some(meta))?;
        Ok(data)
    }
}
