//! Removable volumes: disks carried away and brought back.
//!
//! When the host says a volume is mounted ([`Engine::attach_volume`]), the engine, in order:
//!
//! 1. recognises it without writing: ours, unknown, another archive's, or ours with files that
//!    differ from its manifest; every byte is read and hashed against the manifest;
//! 2. checks, still without writing, every copy the index holds verified there: intact, damaged
//!    or missing. A copy found damaged or missing is doubted, a hint: it is never the source of
//!    another copy until a read of the core finds it whole again;
//! 3. only then tells the archive the volume is reachable and asks it to check every copy there
//!    now (`Command::CheckPlace`), and runs: the archive's own checks record what is damaged or
//!    missing, as a person's requests under the scheduler's bound, beside the writes that wait
//!    for the volume.
//!
//! An unknown volume, or another archive's, is never written: only a person's decision
//! ([`Engine::label_volume`]) labels a blank volume. When the host says the volume is gone
//! ([`Engine::detach_volume`]), its copies are away, never missing. A volume's age runs from
//! its label's first-written time; past the renewal age (or the media's declared life) a
//! warning is given once per run.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

use smriti_core::{Answer, Command, CopyState, ObjectId, PlaceId, WishAnswer, WishKind};
use smriti_layout::native;
use smriti_store::{
    ArchiveId, DefaultRecogniser, FolderSetup, Key, Manifest, Recogniser, Recognition,
    RemovablePlace, VolumeLabel, read_label_in,
};

use crate::copies;
use crate::custody::CustodyBook;
use crate::engine::{Engine, Store};
use crate::error::EngineError;
use crate::ids::{layout_object, store_place};
use crate::volume_settings::{CheckOnAttach, VolumeLogEntry, VolumeSettings};

/// Most volume events kept until they are taken; older ones are dropped and counted.
const EVENTS_MAX: usize = 1_024;
/// A day in milliseconds.
const DAY_MS: u64 = 86_400_000;

/// What the read-only check of a volume found of the copies the index holds verified there.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VolumeCheck {
    /// The volume.
    pub volume: PlaceId,
    /// Copies whose bytes hash to their object.
    pub intact: u64,
    /// Copies with other bytes, sorted.
    pub damaged: Vec<ObjectId>,
    /// Copies not on the volume, sorted.
    pub missing: Vec<ObjectId>,
    /// Copies that could not be read, sorted: neither trusted nor called damaged.
    pub unreadable: Vec<ObjectId>,
}

/// How old a volume is, and whether it should be copied to a fresh disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeAge {
    /// The volume.
    pub volume: PlaceId,
    /// When it was first written, by its label, in milliseconds since 1970.
    pub first_written_ms: u64,
    /// Its age now, by the host's clock.
    pub age_ms: u64,
    /// The age past which it should be renewed: the renewal age, or the media's declared life
    /// when that is shorter.
    pub limit_ms: u64,
    /// True once `age_ms` has reached `limit_ms`.
    pub renewal_due: bool,
}

/// Something that happened to a removable volume.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VolumeEvent {
    /// A mounted volume was recognised.
    Recognised(Recognition),
    /// The copies on an attached volume were checked, before anything was written.
    Checked(VolumeCheck),
    /// The archive was told the volume is reachable.
    Attached(PlaceId),
    /// The volume went away: its copies are away, never missing.
    Detached(PlaceId),
    /// The volume has reached the age at which it should be copied to a fresh disk.
    RenewalDue(VolumeAge),
    /// The volume has been checked out longer than the check-out alert allows.
    CheckedOutTooLong {
        /// The volume.
        volume: PlaceId,
        /// How long it has been out, in milliseconds.
        away_ms: u64,
    },
}

/// What the engine knows of its removable volumes.
#[derive(Default)]
pub(crate) struct Volumes {
    /// The named settings, as the volume log left them.
    pub settings: VolumeSettings,
    /// Every recorded change, in order.
    pub log: Vec<VolumeLogEntry>,
    /// The next record number.
    pub next_number: u64,
    /// Custody, folded from the log.
    pub custody: CustodyBook,
    /// Check-outs already reported as too long: (volume, when checked out).
    pub overdue_reported: BTreeSet<(PlaceId, u64)>,
    /// The host's recogniser; none for the default.
    pub recogniser: Option<Box<dyn Recogniser>>,
    events: VecDeque<VolumeEvent>,
    dropped: u64,
    labels: BTreeMap<PlaceId, VolumeLabel>,
    checks: BTreeMap<PlaceId, VolumeCheck>,
    doubted: BTreeSet<(PlaceId, ObjectId)>,
    warned: BTreeSet<PlaceId>,
}

impl Volumes {
    pub(crate) fn push(&mut self, event: VolumeEvent) {
        if self.events.len() >= EVENTS_MAX {
            let _oldest = self.events.pop_front();
            self.dropped = self.dropped.saturating_add(1);
        }
        self.events.push_back(event);
    }

    /// True when the copy of `object` at `place` was found damaged, missing or unreadable by
    /// the volume check and no read has found it whole since.
    pub fn doubts(&self, place: PlaceId, object: ObjectId) -> bool {
        self.doubted.contains(&(place, object))
    }

    /// Lifts the doubt on a copy when a read of the core hashes it to its object.
    pub fn note_answer(&mut self, kind: &WishKind, answer: &WishAnswer) {
        if let WishKind::Check { place, object } | WishKind::ReadBack { place, object } = kind
            && *answer == WishAnswer::Hashed(*object)
        {
            let _lifted = self.doubted.remove(&(*place, *object));
        }
    }

    /// Keeps a check's result and doubts what it found damaged or missing.
    fn record(&mut self, check: VolumeCheck) {
        let volume = check.volume;
        self.doubted.retain(|(place, _)| *place != volume);
        let doubted = check.damaged.iter().chain(&check.missing);
        for object in doubted.chain(&check.unreadable) {
            let _new = self.doubted.insert((volume, *object));
        }
        let _earlier = self.checks.insert(volume, check.clone());
        self.push(VolumeEvent::Checked(check));
    }
}

/// The age of the volume with `label` at `now_ms`, against the renewal age.
fn age_of(label: &VolumeLabel, renewal_age_ms: u64, now_ms: u64) -> VolumeAge {
    let age_ms = now_ms.saturating_sub(label.first_written_ms);
    let life_ms = label
        .media_life_days
        .map(|days| u64::from(days).saturating_mul(DAY_MS));
    let limit_ms = life_ms.map_or(renewal_age_ms, |life| life.min(renewal_age_ms));
    VolumeAge {
        volume: PlaceId(label.volume.0),
        first_written_ms: label.first_written_ms,
        age_ms,
        limit_ms,
        renewal_due: age_ms >= limit_ms,
    }
}

/// The differences recognition found, as sorted lists of keys.
struct Found<'recognition> {
    missing: &'recognition [Key],
    reread: Vec<&'recognition Key>,
}

impl<'recognition> Found<'recognition> {
    fn of(recognition: &'recognition Recognition) -> Found<'recognition> {
        match recognition {
            Recognition::OursWithDifferences {
                missing,
                extra,
                changed,
                ..
            } => {
                let mut reread: Vec<&Key> = extra.iter().chain(changed).collect();
                reread.sort_unstable();
                Found { missing, reread }
            }
            Recognition::Ours { .. } | Recognition::Unknown | Recognition::OtherArchive { .. } => {
                Found {
                    missing: &[],
                    reread: Vec::new(),
                }
            }
        }
    }
}

/// What the check found of one copy.
enum Outcome {
    Intact,
    Damaged,
    Missing,
    Unreadable,
}

/// Checks one copy without writing: by the manifest when recognition found its file as listed
/// (recognition has hashed it), by reading it again when the file differs from the manifest.
fn check_copy(
    place: &RemovablePlace,
    manifest: &Manifest,
    found: &Found,
    object: ObjectId,
) -> Outcome {
    let Ok(key) = native::content_key(&layout_object(object)) else {
        return Outcome::Missing;
    };
    if found.missing.binary_search(&key).is_ok() {
        return Outcome::Missing;
    }
    if found.reread.binary_search(&&key).is_ok() {
        return match copies::hash(place, object) {
            WishAnswer::Hashed(read) if read == object => Outcome::Intact,
            WishAnswer::Hashed(_other_bytes) => Outcome::Damaged,
            WishAnswer::NotFound => Outcome::Missing,
            WishAnswer::Failed(_)
            | WishAnswer::Done
            | WishAnswer::Published
            | WishAnswer::AlreadyThere
            | WishAnswer::Mismatch
            | WishAnswer::Held { .. }
            | WishAnswer::Removed
            | WishAnswer::Scanned { .. }
            | WishAnswer::Fetched(_)
            | WishAnswer::Compared { .. } => Outcome::Unreadable,
        };
    }
    match manifest.get(&key) {
        Some(entry) if entry.sha256 == object.0 => Outcome::Intact,
        Some(_other_bytes) => Outcome::Damaged,
        None => Outcome::Missing,
    }
}

impl Engine {
    /// The host says a volume is mounted at `path`. Recognises it, checks its copies without
    /// writing, and only then attaches it and runs what waits for it. An unknown volume or
    /// another archive's is reported and left untouched.
    ///
    /// Errors: [`EngineError::VolumeNotConfigured`] for a volume of ours the engine was not
    /// configured with (or any labelled volume when no volume is configured);
    /// [`EngineError::VolumeAttached`] when it is attached already;
    /// [`EngineError::Volume`] when its label, manifest or files cannot be read.
    pub fn attach_volume(&mut self, path: &Path) -> Result<Recognition, EngineError> {
        let Some(archive) = self.archive_of_volumes() else {
            return match read_label_in(path, &self.volumes.settings.folder)? {
                None => Ok(Recognition::Unknown),
                Some(label) => Err(EngineError::VolumeNotConfigured(PlaceId(label.volume.0))),
            };
        };
        let recognition = self.recognise_mounted(path, archive)?;
        self.volumes
            .push(VolumeEvent::Recognised(recognition.clone()));
        let Some(label) = recognition.label().filter(|_| recognition.is_ours()) else {
            return Ok(recognition);
        };
        let volume = PlaceId(label.volume.0);
        let position = self.volume_position(volume, EngineError::VolumeNotConfigured)?;
        if self.spots.get(position).is_some_and(|spot| spot.attached) {
            return Err(EngineError::VolumeAttached(volume));
        }
        let setup = FolderSetup::new(u64::from(self.epoch.0));
        let place = RemovablePlace::open_in(path, &self.volumes.settings.folder, setup)?;
        let check_on_attach = self.volumes.settings.check_on_attach;
        if check_on_attach != CheckOnAttach::Nothing {
            let check = self.check_volume(volume, &place, &recognition)?;
            self.volumes.record(check);
        }
        let _known = self.volumes.labels.insert(volume, label);
        if let Some(spot) = self.spots.get_mut(position) {
            spot.store = Store::Volume(Some(place));
        }
        self.attach(volume)?;
        self.volumes.push(VolumeEvent::Attached(volume));
        if check_on_attach == CheckOnAttach::EngineAndArchive {
            self.ask_archive_check(volume)?;
        }
        let _due = self.check_renewals();
        self.run_until_idle()?;
        Ok(recognition)
    }

    /// Recognises the volume at `path` with the host's recogniser, or the default one.
    fn recognise_mounted(
        &self,
        path: &Path,
        archive: ArchiveId,
    ) -> Result<Recognition, EngineError> {
        let settings = &self.volumes.settings;
        let recogniser: &dyn Recogniser = match &self.volumes.recogniser {
            Some(host) => host.as_ref(),
            None => &DefaultRecogniser,
        };
        Ok(recogniser.recognise(path, &settings.folder, (archive, settings.depth))?)
    }

    /// Asks the archive to check the one copy of `object` at `place`, for a host that read it
    /// and found it was not what its name says, or could not read it. Only that copy falls
    /// due (`Command::CheckCopy`), as a person's request; nothing else at the place is
    /// checked. It does not run: the archive's own work checks it, records the result (intact,
    /// damaged or missing), sets a damaged copy aside and repairs it, so the host that asked
    /// is not held up by the check.
    ///
    /// # Errors
    /// `Refused` when the archive does not take it (an unknown place, or the person's queue
    /// full); any error of the step.
    pub fn request_copy_check(
        &mut self,
        place: PlaceId,
        object: ObjectId,
    ) -> Result<(), EngineError> {
        match self.core.step(&Command::CheckCopy { object, place })? {
            Answer::Taken | Answer::AlreadyHad => Ok(()),
            answer @ (Answer::Refused(_) | Answer::Fault(_)) => Err(EngineError::Refused {
                what: "check copy",
                answer,
            }),
        }
    }

    /// Asks the archive to check every copy at `volume` now: what it finds damaged or missing
    /// is recorded by the archive, not by the engine's own check alone.
    fn ask_archive_check(&mut self, volume: PlaceId) -> Result<(), EngineError> {
        match self.core.step(&Command::CheckPlace(volume))? {
            Answer::Taken | Answer::AlreadyHad => Ok(()),
            answer @ (Answer::Refused(_) | Answer::Fault(_)) => Err(EngineError::Refused {
                what: "check place",
                answer,
            }),
        }
    }

    /// The host says the volume `volume` is gone. The archive is told it is away: its copies
    /// are away, never missing, and nothing is sent to it until it is attached again.
    pub fn detach_volume(&mut self, volume: PlaceId) -> Result<(), EngineError> {
        let position = self.volume_position(volume, EngineError::NotAVolume)?;
        if let Some(spot) = self.spots.get_mut(position) {
            spot.store = Store::Volume(None);
        }
        self.set_away(volume)?;
        self.volumes.push(VolumeEvent::Detached(volume));
        Ok(())
    }

    /// A person's decision: the blank volume mounted at `path` becomes the configured volume
    /// `volume`. Its label (first written now, by the host's clock) and an empty manifest are
    /// written, then it is attached as by [`Engine::attach_volume`]. A volume with any label,
    /// ours or another archive's, is refused with [`EngineError::VolumeNotBlank`].
    pub fn label_volume(
        &mut self,
        path: &Path,
        volume: PlaceId,
    ) -> Result<Recognition, EngineError> {
        let position = self.volume_position(volume, EngineError::NotAVolume)?;
        let spec = self.spots.get(position).and_then(|spot| spot.spec.volume);
        let spec = spec.ok_or(EngineError::NotAVolume(volume))?;
        let folder = self.volumes.settings.folder.clone();
        if read_label_in(path, &folder)?.is_some() {
            return Err(EngineError::VolumeNotBlank);
        }
        let label = VolumeLabel {
            volume: store_place(volume),
            archive: spec.archive,
            first_written_ms: self.core.host_now_ms(),
            media_life_days: self.volumes.settings.media_life_days,
        };
        let setup = FolderSetup::new(u64::from(self.epoch.0));
        let place = RemovablePlace::create_in(path, &folder, label, setup)?;
        native::init(&place)?;
        drop(place);
        self.attach_volume(path)
    }

    /// The ages of the volumes seen in this run; a renewal warning event is given, once per run,
    /// for each that has reached its limit. Returns the ages of those due.
    pub fn check_renewals(&mut self) -> Vec<VolumeAge> {
        let now_ms = self.core.host_now_ms();
        let mut due = Vec::new();
        let labels: Vec<VolumeLabel> = self.volumes.labels.values().copied().collect();
        for label in labels {
            let Some(age) = self.volume_age_at(&label, now_ms) else {
                continue;
            };
            if !age.renewal_due {
                continue;
            }
            due.push(age);
            if self.volumes.warned.insert(age.volume) {
                self.volumes.push(VolumeEvent::RenewalDue(age));
            }
        }
        due
    }

    /// The age of the volume `volume`, if it was seen in this run.
    pub fn volume_age(&self, volume: PlaceId) -> Option<VolumeAge> {
        let label = self.volumes.labels.get(&volume)?;
        self.volume_age_at(label, self.core.host_now_ms())
    }

    /// The last read-only check of the volume `volume` in this run.
    pub fn volume_check(&self, volume: PlaceId) -> Option<&VolumeCheck> {
        self.volumes.checks.get(&volume)
    }

    /// True when the copy of `object` at `place` is doubted: found damaged or missing by the
    /// volume check, and not found whole by a read since.
    pub fn copy_doubted(&self, place: PlaceId, object: ObjectId) -> bool {
        self.volumes.doubts(place, object)
    }

    /// Takes the volume events given since the last call, oldest first, and how many older
    /// ones were dropped because nobody took them.
    pub fn take_volume_events(&mut self) -> (Vec<VolumeEvent>, u64) {
        let dropped = std::mem::take(&mut self.volumes.dropped);
        (self.volumes.events.drain(..).collect(), dropped)
    }

    fn volume_age_at(&self, label: &VolumeLabel, now_ms: u64) -> Option<VolumeAge> {
        let volume = PlaceId(label.volume.0);
        let spot = self.spots.iter().find(|spot| spot.spec.id == volume)?;
        let _volume = spot.spec.volume.as_ref()?;
        Some(age_of(label, self.volumes.settings.renewal_age_ms, now_ms))
    }

    /// The archive id the engine's volumes name; none when no volume is configured.
    fn archive_of_volumes(&self) -> Option<ArchiveId> {
        self.spots
            .iter()
            .find_map(|spot| spot.spec.volume.map(|volume| volume.archive))
    }

    /// The position of the configured volume `volume`; `missing` makes the error otherwise.
    fn volume_position(
        &self,
        volume: PlaceId,
        missing: fn(PlaceId) -> EngineError,
    ) -> Result<usize, EngineError> {
        self.spots
            .iter()
            .position(|spot| spot.spec.id == volume && spot.spec.volume.is_some())
            .ok_or_else(|| missing(volume))
    }

    /// Checks, without writing, every copy the index holds verified at `volume`.
    fn check_volume(
        &self,
        volume: PlaceId,
        place: &RemovablePlace,
        recognition: &Recognition,
    ) -> Result<VolumeCheck, EngineError> {
        let manifest = place.manifest()?;
        let found = Found::of(recognition);
        let mut check = VolumeCheck {
            volume,
            ..VolumeCheck::default()
        };
        for object in self.core.index.objects() {
            let record = self.core.index.record(object)?;
            let held = record.and_then(|record| record.copy_at(volume));
            if !matches!(held, Some(CopyState::Verified { .. })) {
                continue;
            }
            match check_copy(place, &manifest, &found, object) {
                Outcome::Intact => check.intact = check.intact.saturating_add(1),
                Outcome::Damaged => check.damaged.push(object),
                Outcome::Missing => check.missing.push(object),
                Outcome::Unreadable => check.unreadable.push(object),
            }
        }
        Ok(check)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smriti_store::ArchiveId;

    fn label(media_life_days: Option<u32>) -> VolumeLabel {
        VolumeLabel {
            volume: smriti_store::PlaceId([4; 16]),
            archive: ArchiveId([5; 16]),
            first_written_ms: 1_000,
            media_life_days,
        }
    }

    // covers: REQ-VOLUME-010
    #[test]
    fn the_limit_is_the_renewal_age_or_a_shorter_declared_life() {
        let four_years = crate::volume_settings::RENEWAL_AGE_DEFAULT_MS;
        let undeclared = age_of(&label(None), four_years, 1_000 + four_years - 1);
        assert_eq!(
            (undeclared.limit_ms, undeclared.renewal_due),
            (four_years, false)
        );
        let short = age_of(&label(Some(365)), four_years, 1_000 + 365 * DAY_MS);
        assert_eq!((short.limit_ms, short.renewal_due), (365 * DAY_MS, true));
        let long = age_of(&label(Some(36_500)), four_years, 1_000 + four_years);
        assert_eq!((long.limit_ms, long.renewal_due), (four_years, true));
        let before = age_of(&label(None), four_years, 0);
        assert_eq!(before.age_ms, 0, "a label from the future is of age zero");
    }
}
