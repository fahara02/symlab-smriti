//! The named settings of removable volumes, the changes to them, and the record of each change
//! (who, why, when). A record has one byte form: plain text, versioned, every free-text value
//! percent-encoded so it is one word.

use std::path::PathBuf;

use smriti_core::{DomainId, PlaceId};
use smriti_layout::native::manifest::{percent_decode, percent_encode};
use smriti_store::{ArchiveId, Depth, VolumeFolder};

use crate::custody::CustodyChange;

/// Four years of 365.25 days: the default age at which a removable volume should be copied to
/// a fresh disk.
pub const RENEWAL_AGE_DEFAULT_MS: u64 = 126_230_400_000;
/// The shortest renewal age accepted: one day.
pub const RENEWAL_AGE_MIN_MS: u64 = 86_400_000;
/// The longest renewal age accepted: one hundred years of 365.25 days.
pub const RENEWAL_AGE_MAX_MS: u64 = 3_155_760_000_000;
/// The longest declared media life accepted, in days: one hundred years.
pub const MEDIA_LIFE_DAYS_MAX: u32 = 36_525;
/// The longest `who` or `why`, in bytes before encoding.
pub const REASON_BYTES_MAX: usize = 256;
/// The default time a volume may stay checked out before an alert: thirty days.
pub const CHECKOUT_ALERT_DEFAULT_MS: u64 = 2_592_000_000;
/// The shortest check-out alert accepted: one hour.
pub const CHECKOUT_ALERT_MIN_MS: u64 = 3_600_000;
/// The first line of a record.
const RECORD_HEADER: &str = "smriti-volume-setting 1";

/// What happens when a volume of ours is attached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckOnAttach {
    /// Nothing is checked; the volume is attached at once.
    Nothing,
    /// The engine checks the copies without writing before it attaches the volume.
    Engine,
    /// The engine checks, then asks the archive to check every copy there now (the default).
    EngineAndArchive,
}

/// The named settings of removable volumes, for the whole engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeSettings {
    /// `renewal-age-ms`: the age past which a renewal warning is given. Default four years;
    /// from one day to one hundred years.
    pub renewal_age_ms: u64,
    /// `media-life-days`: the media life written on volumes labelled from now on; none when
    /// nobody declared it. Default none; at most one hundred years.
    pub media_life_days: Option<u32>,
    /// `depth`: how closely a mounted volume is compared with its manifest. Default hashes.
    pub depth: Depth,
    /// `folder`: where the label and manifest of volumes labelled from now on lie, and where
    /// recognition looks. Default `.smriti`.
    pub folder: VolumeFolder,
    /// `check-on-attach`: what is checked when a volume of ours is attached. Default the engine
    /// and the archive.
    pub check_on_attach: CheckOnAttach,
    /// `checkout-alert-ms`: how long a volume may stay checked out before it is reported.
    /// Default thirty days; from one hour to one hundred years.
    pub checkout_alert_ms: u64,
}

impl Default for VolumeSettings {
    fn default() -> Self {
        VolumeSettings {
            renewal_age_ms: RENEWAL_AGE_DEFAULT_MS,
            media_life_days: None,
            depth: Depth::Hashes,
            folder: VolumeFolder::default(),
            check_on_attach: CheckOnAttach::EngineAndArchive,
            checkout_alert_ms: CHECKOUT_ALERT_DEFAULT_MS,
        }
    }
}

/// A volume registered with the engine: the place, where it is usually mounted, where it sits
/// in the tree of what fails together, and the archive it belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeRegistration {
    /// The place's id.
    pub id: PlaceId,
    /// Where it is usually mounted.
    pub root: PathBuf,
    /// Its site, device and volume nodes.
    pub nodes: (DomainId, DomainId, DomainId),
    /// The archive.
    pub archive: ArchiveId,
}

/// One change of the removable-volume settings or of the volumes registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VolumeChange {
    /// Sets `renewal-age-ms`.
    RenewalAge(u64),
    /// Sets `media-life-days`.
    MediaLife(Option<u32>),
    /// Sets `depth`.
    Depth(Depth),
    /// Sets `folder`.
    Folder(VolumeFolder),
    /// Sets `check-on-attach`.
    CheckOnAttach(CheckOnAttach),
    /// Sets `checkout-alert-ms`.
    CheckoutAlert(u64),
    /// A change of a volume's custody.
    Custody(CustodyChange),
    /// Registers a volume, live.
    Register(VolumeRegistration),
    /// Retires a volume, live: the engine no longer attaches it. Its copies and its place in
    /// the archive stay.
    Retire(PlaceId),
}

/// Why a change was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingProblem {
    /// The renewal age is outside one day to one hundred years.
    RenewalAge,
    /// The media life is zero or longer than one hundred years.
    MediaLife,
    /// `who` is empty, or `who` or `why` is longer than 256 bytes.
    Reason,
    /// The check-out alert is outside one hour to one hundred years.
    CheckoutAlert,
    /// A custody text is empty or longer than 256 bytes.
    Custody,
}

/// One change as recorded: its number and writer, when, who made it, why, and what.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeLogEntry {
    /// The record's number, one more than any seen.
    pub number: u64,
    /// The engine that wrote it.
    pub writer: PlaceId,
    /// When, by the host's clock, in milliseconds since 1970.
    pub at_ms: u64,
    /// Who made the change.
    pub who: String,
    /// Why.
    pub why: String,
    /// The change.
    pub change: VolumeChange,
}

impl VolumeChange {
    /// Checks the change's value.
    pub fn check(&self) -> Result<(), SettingProblem> {
        match self {
            VolumeChange::RenewalAge(age)
                if !(RENEWAL_AGE_MIN_MS..=RENEWAL_AGE_MAX_MS).contains(age) =>
            {
                Err(SettingProblem::RenewalAge)
            }
            VolumeChange::MediaLife(Some(days)) if *days == 0 || *days > MEDIA_LIFE_DAYS_MAX => {
                Err(SettingProblem::MediaLife)
            }
            VolumeChange::CheckoutAlert(alert)
                if !(CHECKOUT_ALERT_MIN_MS..=RENEWAL_AGE_MAX_MS).contains(alert) =>
            {
                Err(SettingProblem::CheckoutAlert)
            }
            VolumeChange::Custody(change) if !change.fits() => Err(SettingProblem::Custody),
            VolumeChange::RenewalAge(_)
            | VolumeChange::CheckoutAlert(_)
            | VolumeChange::Custody(_)
            | VolumeChange::MediaLife(_)
            | VolumeChange::Depth(_)
            | VolumeChange::Folder(_)
            | VolumeChange::CheckOnAttach(_)
            | VolumeChange::Register(_)
            | VolumeChange::Retire(_) => Ok(()),
        }
    }

    /// Applies a setting change; a registration or retirement changes no setting.
    pub fn apply(&self, settings: &mut VolumeSettings) {
        match self {
            VolumeChange::RenewalAge(age) => settings.renewal_age_ms = *age,
            VolumeChange::MediaLife(days) => settings.media_life_days = *days,
            VolumeChange::Depth(depth) => settings.depth = *depth,
            VolumeChange::Folder(folder) => settings.folder = folder.clone(),
            VolumeChange::CheckOnAttach(check) => settings.check_on_attach = *check,
            VolumeChange::CheckoutAlert(alert) => settings.checkout_alert_ms = *alert,
            VolumeChange::Register(_) | VolumeChange::Retire(_) | VolumeChange::Custody(_) => {}
        }
    }

    /// The change as one line's value.
    fn encode(&self) -> String {
        match self {
            VolumeChange::RenewalAge(age) => format!("renewal-age-ms {age}"),
            VolumeChange::MediaLife(None) => "media-life-days undeclared".to_owned(),
            VolumeChange::MediaLife(Some(days)) => format!("media-life-days {days}"),
            VolumeChange::Depth(Depth::Sizes) => "depth sizes".to_owned(),
            VolumeChange::Depth(Depth::Hashes) => "depth hashes".to_owned(),
            VolumeChange::Folder(folder) => format!("folder {folder}"),
            VolumeChange::CheckOnAttach(check) => format!("check-on-attach {}", check_word(*check)),
            VolumeChange::Register(volume) => register_line(volume),
            VolumeChange::Retire(id) => format!("retire {}", hex(id.0)),
            VolumeChange::CheckoutAlert(alert) => format!("checkout-alert-ms {alert}"),
            VolumeChange::Custody(change) => change.encode(),
        }
    }

    /// Reads a change written by `encode`.
    fn decode(text: &str) -> Option<VolumeChange> {
        let (name, value) = text.split_once(' ')?;
        match name {
            "register" => Some(VolumeChange::Register(register_from(value)?)),
            "retire" => Some(VolumeChange::Retire(PlaceId(ArchiveId::from_hex(value)?.0))),
            "renewal-age-ms" | "media-life-days" | "depth" | "folder" | "check-on-attach"
            | "checkout-alert-ms" => setting_from(name, value),
            other => Some(VolumeChange::Custody(CustodyChange::decode(other, value)?)),
        }
    }
}

/// Reads a setting change's value.
fn setting_from(name: &str, value: &str) -> Option<VolumeChange> {
    let change = match (name, value) {
        ("renewal-age-ms", _) => VolumeChange::RenewalAge(number(value)?),
        ("media-life-days", "undeclared") => VolumeChange::MediaLife(None),
        ("media-life-days", _) => {
            VolumeChange::MediaLife(Some(u32::try_from(number(value)?).ok()?))
        }
        ("depth", "sizes") => VolumeChange::Depth(Depth::Sizes),
        ("depth", "hashes") => VolumeChange::Depth(Depth::Hashes),
        ("folder", _) => VolumeChange::Folder(VolumeFolder::new(value).ok()?),
        ("check-on-attach", _) => VolumeChange::CheckOnAttach(check_from(value)?),
        ("checkout-alert-ms", _) => VolumeChange::CheckoutAlert(number(value)?),
        _other => return None,
    };
    Some(change)
}

impl VolumeLogEntry {
    /// Checks the reasons and the change.
    pub fn check(&self) -> Result<(), SettingProblem> {
        let reasons_fit = !self.who.is_empty()
            && self.who.len() <= REASON_BYTES_MAX
            && self.why.len() <= REASON_BYTES_MAX;
        if !reasons_fit {
            return Err(SettingProblem::Reason);
        }
        self.change.check()
    }

    /// The record's bytes.
    pub fn encode(&self) -> Vec<u8> {
        format!(
            "{RECORD_HEADER}\nnumber {}\nwriter {}\nat-ms {}\nwho {}\nwhy {}\nchange {}\n",
            self.number,
            hex(self.writer.0),
            self.at_ms,
            percent_encode(&self.who),
            percent_encode(&self.why),
            self.change.encode()
        )
        .into_bytes()
    }

    /// Reads a record; none for any bytes [`VolumeLogEntry::encode`] would not write.
    pub fn decode(bytes: &[u8]) -> Option<VolumeLogEntry> {
        let entry = fields(std::str::from_utf8(bytes).ok()?)?;
        (entry.encode() == bytes && entry.check().is_ok()).then_some(entry)
    }
}

/// Reads the fields of a record's text, in order.
fn fields(text: &str) -> Option<VolumeLogEntry> {
    let mut lines = text.split_terminator('\n');
    (lines.next()? == RECORD_HEADER).then_some(())?;
    let mut field = |name: &str| lines.next()?.strip_prefix(name)?.strip_prefix(' ');
    Some(VolumeLogEntry {
        number: number(field("number")?)?,
        writer: PlaceId(ArchiveId::from_hex(field("writer")?)?.0),
        at_ms: number(field("at-ms")?)?,
        who: percent_decode(field("who")?)?,
        why: percent_decode(field("why")?)?,
        change: VolumeChange::decode(field("change")?)?,
    })
}

/// The word of a check-on-attach value.
fn check_word(check: CheckOnAttach) -> &'static str {
    match check {
        CheckOnAttach::Nothing => "nothing",
        CheckOnAttach::Engine => "engine",
        CheckOnAttach::EngineAndArchive => "engine-and-archive",
    }
}

/// The check-on-attach value of a word.
fn check_from(word: &str) -> Option<CheckOnAttach> {
    [
        CheckOnAttach::Nothing,
        CheckOnAttach::Engine,
        CheckOnAttach::EngineAndArchive,
    ]
    .into_iter()
    .find(|check| check_word(*check) == word)
}

/// The value of a registration line.
fn register_line(volume: &VolumeRegistration) -> String {
    let (site, device, node) = volume.nodes;
    let root = percent_encode(&volume.root.to_string_lossy());
    format!(
        "register {} {} {} {} {} {root}",
        hex(volume.id.0),
        volume.archive,
        site.0,
        device.0,
        node.0
    )
}

/// Reads a registration line's value.
fn register_from(value: &str) -> Option<VolumeRegistration> {
    let mut parts = value.split(' ');
    let id = PlaceId(ArchiveId::from_hex(parts.next()?)?.0);
    let archive = ArchiveId::from_hex(parts.next()?)?;
    let mut node = || u32::try_from(number(parts.next()?)?).ok().map(DomainId);
    let nodes = (node()?, node()?, node()?);
    let root = PathBuf::from(percent_decode(parts.next()?)?);
    parts.next().is_none().then_some(VolumeRegistration {
        id,
        root,
        nodes,
        archive,
    })
}

/// Lowercase hexadecimal of an id.
fn hex(bytes: [u8; 16]) -> String {
    smriti_store::to_hex(&bytes)
}

/// A decimal number of plain digits.
fn number(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(change: VolumeChange) -> VolumeLogEntry {
        VolumeLogEntry {
            number: 7,
            writer: PlaceId([1; 16]),
            at_ms: 1_800_000_000_000,
            who: "a keeper".to_owned(),
            why: "disks of this make fail early, 50% by year two".to_owned(),
            change,
        }
    }

    // covers: REQ-VOLUME-011
    #[test]
    fn every_change_round_trips_with_one_byte_form() {
        let changes = [
            VolumeChange::RenewalAge(RENEWAL_AGE_MIN_MS),
            VolumeChange::MediaLife(None),
            VolumeChange::MediaLife(Some(3_650)),
            VolumeChange::Depth(Depth::Sizes),
            VolumeChange::Folder(VolumeFolder::new(".volume").unwrap()),
            VolumeChange::CheckOnAttach(CheckOnAttach::Engine),
            VolumeChange::Register(VolumeRegistration {
                id: PlaceId([4; 16]),
                root: PathBuf::from("/media/disk one"),
                nodes: (DomainId(1), DomainId(2), DomainId(3)),
                archive: ArchiveId([5; 16]),
            }),
            VolumeChange::Retire(PlaceId([4; 16])),
            VolumeChange::CheckoutAlert(CHECKOUT_ALERT_MIN_MS),
            VolumeChange::Custody(CustodyChange::CheckIn {
                volume: PlaceId([4; 16]),
                returned_by: "person 12".to_owned(),
                location: "shelf 2, room B".to_owned(),
                condition: "case cracked, disk fine".to_owned(),
            }),
        ];
        for change in changes {
            let written = entry(change);
            assert_eq!(VolumeLogEntry::decode(&written.encode()), Some(written));
        }
        assert_eq!(VolumeLogEntry::decode(b"other\n"), None);
    }

    // covers: REQ-VOLUME-011
    #[test]
    fn values_out_of_range_are_refused() {
        let check = |change| entry(change).check();
        assert_eq!(
            check(VolumeChange::RenewalAge(1)),
            Err(SettingProblem::RenewalAge)
        );
        assert_eq!(
            check(VolumeChange::RenewalAge(RENEWAL_AGE_MAX_MS + 1)),
            Err(SettingProblem::RenewalAge)
        );
        assert_eq!(
            check(VolumeChange::MediaLife(Some(0))),
            Err(SettingProblem::MediaLife)
        );
        let mut nobody = entry(VolumeChange::Depth(Depth::Hashes));
        nobody.who = String::new();
        assert_eq!(nobody.check(), Err(SettingProblem::Reason));
        let bad = entry(VolumeChange::RenewalAge(1)).encode();
        assert_eq!(
            VolumeLogEntry::decode(&bad),
            None,
            "a refused value never replays"
        );
    }
}
