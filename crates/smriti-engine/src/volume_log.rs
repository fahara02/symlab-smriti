//! The volume log: every change of the removable-volume settings, of the volumes registered and
//! of their custody, as one create-only record per change at every attached folder place
//! (`volume-log/<number>-<writer>`), so the files are enough. At opening the records of all
//! places are merged by (number, writer) and replayed over the defaults and the configured
//! volumes, which gives the same settings, volumes and custody as before.

use std::collections::BTreeMap;
use std::io::Read;
use std::ops::ControlFlow;

use smriti_core::PlaceId;
use smriti_store::{Key, Listed, Place, PlaceError, Prefix, Recogniser};

use crate::config::{PlaceSpec, VolumeSpec};
use crate::custody::{Custody, CustodyChange};
use crate::engine::{Engine, Spot, Store, declarations};
use crate::error::EngineError;
use crate::volume::VolumeEvent;
use crate::volume_settings::{VolumeChange, VolumeLogEntry, VolumeRegistration, VolumeSettings};

/// The folder of the volume log at each place.
pub const VOLUME_LOG_FOLDER: &str = "volume-log";
/// The longest record read, in bytes.
const RECORD_BYTES_MAX: u64 = 8_192;

/// Who records a change, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reason {
    /// The person's id.
    pub who: String,
    /// Why.
    pub why: String,
}

impl Reason {
    /// A reason given by `who` for `why`.
    pub fn new(who: &str, why: &str) -> Reason {
        Reason {
            who: who.to_owned(),
            why: why.to_owned(),
        }
    }
}

/// A check-out: who takes the volume, and where to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckOut {
    /// Who takes it.
    pub taken_by: String,
    /// Where to.
    pub to: String,
}

/// A check-in: who returns the volume, where it is kept now, and the state it came back in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckIn {
    /// Who returns it.
    pub returned_by: String,
    /// Where it is kept now.
    pub location: String,
    /// The state it came back in.
    pub condition: String,
}

/// The key of a record.
fn record_key(number: u64, writer: PlaceId) -> Result<Key, EngineError> {
    let text = format!(
        "{VOLUME_LOG_FOLDER}/{number:020}-{}",
        smriti_store::to_hex(&writer.0)
    );
    Key::new(&text).map_err(|problem| EngineError::Journal(PlaceError::InvalidKey(problem)))
}

/// Every record at the folder places, by key; a key whose copies all fail to read is an error.
fn read_records(spots: &[Spot]) -> Result<BTreeMap<Key, VolumeLogEntry>, EngineError> {
    let mut found: BTreeMap<Key, Option<VolumeLogEntry>> = BTreeMap::new();
    for place in spots
        .iter()
        .filter(|spot| is_folder(spot))
        .filter_map(Spot::place)
    {
        let mut keys: Vec<Key> = Vec::new();
        let prefix = Prefix::new(VOLUME_LOG_FOLDER).map_err(PlaceError::from);
        let prefix = prefix.map_err(EngineError::Journal)?;
        let _end = place
            .list(&prefix, &mut |listed: Listed| {
                keys.push(listed.key);
                ControlFlow::Continue(())
            })
            .map_err(EngineError::Journal)?;
        for key in keys {
            let entry = read_record(place, &key);
            let slot = found.entry(key).or_default();
            if slot.is_none() {
                *slot = entry;
            }
        }
    }
    found
        .into_iter()
        .map(|(key, entry)| match entry {
            Some(entry) => Ok((key, entry)),
            None => Err(EngineError::VolumeLogUnreadable(key)),
        })
        .collect()
}

/// One record read and checked; none when it cannot be read or is not a record.
fn read_record(place: &dyn Place, key: &Key) -> Option<VolumeLogEntry> {
    let mut bytes = Vec::new();
    let reader = place.get(key).ok()?;
    let _count = reader.take(RECORD_BYTES_MAX).read_to_end(&mut bytes).ok()?;
    VolumeLogEntry::decode(&bytes)
}

/// True for a place opened at start (a folder, sealed or not, or an S3 place), where the
/// volume log lies; false for a removable volume.
fn is_folder(spot: &Spot) -> bool {
    !matches!(spot.store, Store::Volume(_))
}

/// A volume spot for a registration, away until attached.
fn volume_spot(registration: &VolumeRegistration) -> Spot {
    let spec = PlaceSpec::removable(
        registration.root.clone(),
        registration.id,
        registration.nodes,
        VolumeSpec::new(registration.archive),
    );
    Spot {
        spec,
        store: Store::Volume(None),
        attached: false,
    }
}

impl Engine {
    /// Replays the volume log of the folder places over the defaults: called at opening,
    /// before the places are declared and attached.
    pub(crate) fn replay_volume_log(&mut self) -> Result<(), EngineError> {
        for entry in read_records(&self.spots)?.into_values() {
            self.fold_volume_entry(entry);
        }
        Ok(())
    }

    /// Folds one record into the settings, the volumes and custody.
    fn fold_volume_entry(&mut self, entry: VolumeLogEntry) {
        entry.change.apply(&mut self.volumes.settings);
        self.volumes.custody.apply(&entry);
        match &entry.change {
            VolumeChange::Register(registration) => {
                let id = registration.id;
                self.spots.retain(|spot| spot.spec.id != id);
                self.spots.push(volume_spot(registration));
            }
            VolumeChange::Retire(id) => self
                .spots
                .retain(|spot| spot.spec.id != *id || spot.spec.volume.is_none()),
            VolumeChange::RenewalAge(_)
            | VolumeChange::MediaLife(_)
            | VolumeChange::Depth(_)
            | VolumeChange::Folder(_)
            | VolumeChange::CheckOnAttach(_)
            | VolumeChange::CheckoutAlert(_)
            | VolumeChange::Custody(_) => {}
        }
        let next = entry.number.saturating_add(1);
        self.volumes.next_number = self.volumes.next_number.max(next);
        self.volumes.log.push(entry);
    }

    /// Records a change, by `reason.who` for `reason.why`, at every attached folder place, then
    /// applies it. A value out of range is refused with [`EngineError::VolumeSetting`]; a
    /// registration of a known place, or a retirement or custody change of a place that is not
    /// a volume, with [`EngineError::NotAVolume`].
    pub fn change_volumes(
        &mut self,
        change: VolumeChange,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        let entry = VolumeLogEntry {
            number: self.volumes.next_number,
            writer: self.settings.values().writer,
            at_ms: self.core.host_now_ms(),
            who: reason.who.clone(),
            why: reason.why.clone(),
            change,
        };
        entry.check().map_err(EngineError::VolumeSetting)?;
        self.allowed(&entry.change)?;
        if let VolumeChange::Retire(id) = entry.change
            && self
                .spots
                .iter()
                .any(|spot| spot.spec.id == id && spot.attached)
        {
            self.detach_volume(id)?;
        }
        self.write_record(&entry)?;
        self.fold_volume_entry(entry.clone());
        if matches!(entry.change, VolumeChange::Register(_)) {
            for command in declarations(&self.spots, self.core.archive.places()) {
                self.core.expect_taken(&command, "volume declaration")?;
            }
        }
        Ok(entry)
    }

    /// Refuses a change that names the wrong kind of place.
    fn allowed(&self, change: &VolumeChange) -> Result<(), EngineError> {
        let is_volume = |id: PlaceId| {
            self.spots
                .iter()
                .any(|spot| spot.spec.id == id && spot.spec.volume.is_some())
        };
        match change {
            VolumeChange::Register(registration) => {
                let known = self
                    .spots
                    .iter()
                    .any(|spot| spot.spec.id == registration.id);
                (!known)
                    .then_some(())
                    .ok_or(EngineError::VolumeAttached(registration.id))
            }
            VolumeChange::Retire(id) => is_volume(*id)
                .then_some(())
                .ok_or(EngineError::NotAVolume(*id)),
            VolumeChange::Custody(custody) => {
                let id = custody.volume();
                is_volume(id)
                    .then_some(())
                    .ok_or(EngineError::NotAVolume(id))
            }
            VolumeChange::RenewalAge(_)
            | VolumeChange::MediaLife(_)
            | VolumeChange::Depth(_)
            | VolumeChange::Folder(_)
            | VolumeChange::CheckOnAttach(_)
            | VolumeChange::CheckoutAlert(_) => Ok(()),
        }
    }

    /// Writes a record create-only at every attached folder place; at least one must take it.
    fn write_record(&self, entry: &VolumeLogEntry) -> Result<(), EngineError> {
        let key = record_key(entry.number, entry.writer)?;
        let bytes = entry.encode();
        let mut written: u32 = 0;
        let mut last: Option<PlaceError> = None;
        let places = self
            .spots
            .iter()
            .filter(|spot| is_folder(spot) && spot.attached);
        for place in places.filter_map(Spot::place) {
            match place.put_new(&key, &mut bytes.as_slice()) {
                Ok(_)
                | Err(PlaceError::Exists {
                    same_bytes: true, ..
                }) => written = written.saturating_add(1),
                Err(error) => last = Some(error),
            }
        }
        if written == 0 {
            let error = last.unwrap_or(PlaceError::Internal("no folder place attached"));
            return Err(EngineError::Journal(error));
        }
        Ok(())
    }

    /// Registers a volume, live; it is attached when the host says it is mounted.
    pub fn register_volume(
        &mut self,
        registration: VolumeRegistration,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        self.change_volumes(VolumeChange::Register(registration), reason)
    }

    /// Retires a volume, live: detached if attached, and no longer attached. Its copies and its
    /// place in the archive stay.
    pub fn retire_volume(
        &mut self,
        volume: PlaceId,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        self.change_volumes(VolumeChange::Retire(volume), reason)
    }

    /// Records where the volume is kept.
    pub fn set_volume_location(
        &mut self,
        volume: PlaceId,
        location: &str,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        let location = location.to_owned();
        let change = CustodyChange::Location { volume, location };
        self.change_volumes(VolumeChange::Custody(change), reason)
    }

    /// Records the person who keeps the volume.
    pub fn set_volume_custodian(
        &mut self,
        volume: PlaceId,
        person: &str,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        let person = person.to_owned();
        let change = CustodyChange::Custodian { volume, person };
        self.change_volumes(VolumeChange::Custody(change), reason)
    }

    /// Records that the volume was taken away; `reason.why` says why.
    pub fn check_out_volume(
        &mut self,
        volume: PlaceId,
        out: CheckOut,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        let change = CustodyChange::CheckOut {
            volume,
            taken_by: out.taken_by,
            to: out.to,
        };
        self.change_volumes(VolumeChange::Custody(change), reason)
    }

    /// Records that the volume was brought back, where it is kept now and its condition.
    pub fn check_in_volume(
        &mut self,
        volume: PlaceId,
        back: CheckIn,
        reason: &Reason,
    ) -> Result<VolumeLogEntry, EngineError> {
        let change = CustodyChange::CheckIn {
            volume,
            returned_by: back.returned_by,
            location: back.location,
            condition: back.condition,
        };
        self.change_volumes(VolumeChange::Custody(change), reason)
    }

    /// Where the volume is and who keeps it, as people recorded.
    pub fn volume_custody(&self, volume: PlaceId) -> Custody {
        self.volumes.custody.of(volume)
    }

    /// Every custody record of the volume, oldest first.
    pub fn custody_history(&self, volume: PlaceId) -> Vec<VolumeLogEntry> {
        self.volumes
            .log
            .iter()
            .filter(|entry| {
                matches!(&entry.change, VolumeChange::Custody(change) if change.volume() == volume)
            })
            .cloned()
            .collect()
    }

    /// The volumes checked out at least as long as `checkout-alert-ms`, with how long; an
    /// event [`VolumeEvent::CheckedOutTooLong`] is given once per check-out.
    pub fn overdue_volumes(&mut self) -> Vec<(PlaceId, u64)> {
        let now_ms = self.core.host_now_ms();
        let limit = self.volumes.settings.checkout_alert_ms;
        let overdue = self.volumes.custody.overdue(now_ms, limit);
        for (volume, away_ms) in &overdue {
            let since = now_ms.saturating_sub(*away_ms);
            if self.volumes.overdue_reported.insert((*volume, since)) {
                let event = VolumeEvent::CheckedOutTooLong {
                    volume: *volume,
                    away_ms: *away_ms,
                };
                self.volumes.push(event);
            }
        }
        overdue
    }

    /// The removable-volume settings as they stand.
    pub fn volume_settings(&self) -> &VolumeSettings {
        &self.volumes.settings
    }

    /// Every recorded change, oldest first.
    pub fn volume_log(&self) -> &[VolumeLogEntry] {
        &self.volumes.log
    }

    /// Sets the host's recogniser, which must not write to a volume; the default reads the
    /// label and compares the files with the manifest.
    pub fn set_recogniser(&mut self, recogniser: Box<dyn Recogniser>) {
        self.volumes.recogniser = Some(recogniser);
    }
}
