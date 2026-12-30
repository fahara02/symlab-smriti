//! The configuration file: one TOML file naming the engine's home folder, its own UUID, how an
//! adopted tree's manifests are read, the core's settings, and the places. Relative paths are
//! read from the configuration file's own folder.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use smriti_core::{PlaceId, Settings, SettingsDraft};
use smriti_engine::{EngineConfig, PlaceSpec, VolumeSpec};
use smriti_layout::adopted::AdoptConfig;
use smriti_store::ArchiveId;

use crate::ids::{domain_id, parse_place, place_text};
use s3::{PlaceKind, S3Section};

mod s3;
use crate::out::CliError;
use crate::settings::SettingsSection;

/// Milliseconds in a day.
const DAY_MS: u64 = 86_400_000;
/// The longest time between two checks of a copy, in days, when a place does not say.
const CHECK_AGE_DAYS_DEFAULT: u64 = 30;
/// The configuration file read when none is named.
pub const DEFAULT_CONFIG: &str = "smriti.toml";

/// The file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    home: PathBuf,
    writer: String,
    /// The archive's UUID, written on every removable volume it labels; needed once a place
    /// is removable.
    archive: Option<String>,
    #[serde(default)]
    adopt: AdoptSection,
    #[serde(default)]
    settings: SettingsSection,
    #[serde(default, rename = "place")]
    places: Vec<PlaceSection>,
    api: Option<ApiSection>,
}

/// The `[api]` table: with it, `smriti run` serves the control API.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetentionSection {
    /// `key=value`.
    label: String,
    /// Days kept from the offer.
    days: u64,
}

/// `[api]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiSection {
    /// The unix socket (unix; default `<home>/api.sock`).
    socket: Option<PathBuf>,
    /// A loopback TCP port instead of the socket (0: the system chooses).
    port: Option<u16>,
    /// The token file (default `<home>/api.token`), mode 0600 on unix.
    token_file: Option<PathBuf>,
    /// Folders offered files may be read from.
    #[serde(default)]
    offer_roots: Vec<PathBuf>,
    /// Folders fetched files may be written to.
    #[serde(default)]
    fetch_roots: Vec<PathBuf>,
    /// Start in read-only mode.
    #[serde(default)]
    read_only: bool,
    /// Retention by label: `[[api.retention]] label = "key=value"`, `days = N`.
    #[serde(default)]
    retention: Vec<RetentionSection>,
    /// The signing key file for removal certificates.
    certificate_key: Option<PathBuf>,
}

/// How the control API is served, its paths read from the file's folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiSettings {
    /// The unix socket, when not TCP.
    pub socket: Option<PathBuf>,
    /// The loopback port, when TCP.
    pub port: Option<u16>,
    /// The token file.
    pub token_file: Option<PathBuf>,
    /// Folders offered files may be read from.
    pub offer_roots: Vec<PathBuf>,
    /// Folders fetched files may be written to.
    pub fetch_roots: Vec<PathBuf>,
    /// Start in read-only mode.
    pub read_only: bool,
    /// The signing key file for removal certificates.
    pub certificate_key: Option<PathBuf>,
    /// Retention by label: (key, value, days).
    pub retention: Vec<(String, String, u64)>,
}

/// The `[adopt]` table.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct AdoptSection {
    manifest_suffix: Option<String>,
    foreign_digest_method: Option<String>,
    foreign_digest_pointer: Option<String>,
    whole_digest_pointer: Option<String>,
    skipped_folders: Option<Vec<String>>,
}

/// One `[[place]]` table.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlaceSection {
    name: String,
    root: PathBuf,
    id: String,
    site: String,
    device: String,
    volume: String,
    #[serde(default = "yes")]
    can_hold: bool,
    #[serde(default)]
    offline_only: bool,
    check_age_days: Option<u64>,
    /// A removable volume: opened when the host says it is mounted at `root`, offline-only,
    /// and granting no holds.
    #[serde(default)]
    removable: bool,
    /// Seal every file written here (encryption at rest) with per-object data keys kept in the
    /// home, wrapped by tenants' keys (`smriti seal-key tenant new archive` first).
    #[serde(default)]
    sealed: bool,
    /// The place's own key from before per-object keys, in a file outside the place: its old
    /// copies are still read, and the place counts as sealed.
    seal_key: Option<PathBuf>,
    /// The escrow bundle of the seal key, outside the place (`smriti seal-key escrow`); a
    /// place with `seal_key` and no bundle, or a bundle of another key, is refused at opening.
    seal_escrow: Option<PathBuf>,
    /// `"folder"` (the default) or `"s3"`: an S3-compatible bucket named by the `[place.s3]`
    /// table, `root` then being the local spool folder; it must be sealed.
    #[serde(default)]
    kind: PlaceKind,
    /// The bucket of an S3 place.
    s3: Option<S3Section>,
}

/// The default of `can_hold`.
fn yes() -> bool {
    true
}

/// One place with the names a person gave it.
#[derive(Clone, Debug)]
pub struct PlaceInfo {
    /// Its name in this file.
    pub name: String,
    /// Its UUID.
    pub id: PlaceId,
    /// Its folder (for an S3 place, its local spool folder).
    pub root: PathBuf,
    /// Whether it is an S3-compatible bucket.
    pub remote: bool,
    /// Its site's name.
    pub site: String,
    /// Its device's name.
    pub device: String,
    /// Its volume's name.
    pub volume: String,
}

/// The configuration, read and checked.
#[derive(Clone, Debug)]
pub struct Loaded {
    /// The file it was read from.
    pub path: PathBuf,
    /// What the engine is opened with.
    pub engine: EngineConfig,
    /// How an adopted tree is read.
    pub adopt: AdoptConfig,
    /// The places with their names, in the file's order.
    pub places: Vec<PlaceInfo>,
    /// The control API, when the file has an `[api]` table.
    pub api: Option<ApiSettings>,
}

impl Loaded {
    /// The place named `text` (or with that UUID).
    pub fn place(&self, text: &str) -> Option<&PlaceInfo> {
        let id = parse_place(text);
        self.places
            .iter()
            .find(|place| place.name == text || Some(place.id) == id)
    }

    /// The name of the place `id`, or its UUID when the file does not name it.
    pub fn place_name(&self, id: PlaceId) -> String {
        self.places
            .iter()
            .find(|place| place.id == id)
            .map_or_else(|| place_text(id), |place| place.name.clone())
    }

    /// The places whose folders can be seen now. S3 places are left out: reading them needs
    /// the store (`rebuild-index` reads every place, S3 places included).
    pub fn reachable(&self) -> Vec<PlaceSpec> {
        self.engine
            .places
            .iter()
            .filter(|spec| spec.s3.is_none() && spec.root.is_dir())
            .cloned()
            .collect()
    }
}

/// Reads and checks the configuration at `path`.
pub fn load(path: &Path) -> Result<Loaded, CliError> {
    let text = fs::read_to_string(path).map_err(|error| {
        CliError::failed(format!("cannot read config {}: {error}", path.display()))
    })?;
    let file: FileConfig = toml::from_str(&text)
        .map_err(|error| CliError::failed(format!("config {}: {error}", path.display())))?;
    let base = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let problems = problems_of(&file);
    if !problems.is_empty() {
        let message = format!("config {}: {}", path.display(), problems.join("; "));
        return Err(CliError::failed(message));
    }
    build(path, base, file)
        .map_err(|problem| CliError::failed(format!("config {}: {problem}", path.display())))
}

/// Makes the loaded configuration from a file whose names were checked.
fn build(path: &Path, base: &Path, file: FileConfig) -> Result<Loaded, String> {
    let writer = parse_place(&file.writer)
        .ok_or_else(|| format!("writer {:?} is not a UUID", file.writer))?;
    let mut settings = SettingsDraft::new(writer);
    file.settings.draft(&mut settings)?;
    let mut specs = Vec::new();
    let mut places = Vec::new();
    let archive = archive_of(file.archive.as_deref())?;
    for section in &file.places {
        let (mut spec, info) = place_of(base, section)?;
        if section.removable {
            spec = removable(spec, section, archive)?;
        } else if section.sealed || (section.seal_key.is_some() && section.seal_escrow.is_some()) {
            spec.tenant_keys = Some(base.join(&file.home));
        }
        spec = s3::apply(&section.name, section.kind, section.s3.as_ref(), spec)?;
        specs.push(spec);
        places.push(info);
    }
    let engine = EngineConfig {
        home: base.join(&file.home),
        settings,
        places: specs,
    };
    let api = file.api.as_ref().map(|section| api_settings(base, section));
    Ok(Loaded {
        path: path.to_path_buf(),
        engine,
        adopt: adopt_of(&file.adopt),
        places,
        api,
    })
}

/// The archive's UUID, when the file names one.
fn archive_of(text: Option<&str>) -> Result<Option<ArchiveId>, String> {
    text.map(|text| {
        parse_place(text)
            .map(|id| ArchiveId(id.0))
            .ok_or_else(|| format!("archive {text:?} is not a UUID"))
    })
    .transpose()
}

/// The spec of a removable volume at the place's folder; it needs the archive's UUID.
fn removable(
    spec: PlaceSpec,
    section: &PlaceSection,
    archive: Option<ArchiveId>,
) -> Result<PlaceSpec, String> {
    if section.sealed {
        return Err(format!(
            "place {:?}: a removable volume cannot be sealed yet",
            section.name
        ));
    }
    let archive = archive.ok_or_else(|| {
        format!(
            "place {:?} is removable: the file needs `archive = \"<uuid>\"`",
            section.name
        )
    })?;
    let mut volume = PlaceSpec::removable(spec.root, spec.id, spec.nodes, VolumeSpec::new(archive));
    volume.check_age_ms = spec.check_age_ms;
    Ok(volume)
}

/// The engine's spec of one place, and its names.
fn place_of(base: &Path, section: &PlaceSection) -> Result<(PlaceSpec, PlaceInfo), String> {
    let id = parse_place(&section.id).ok_or_else(|| {
        format!(
            "place {:?}: id {:?} is not a UUID",
            section.name, section.id
        )
    })?;
    let days = section.check_age_days.unwrap_or(CHECK_AGE_DAYS_DEFAULT);
    let check_age_ms = days
        .checked_mul(DAY_MS)
        .filter(|ms| *ms > 0)
        .ok_or_else(|| format!("place {:?}: check_age_days {days}", section.name))?;
    let nodes = (
        domain_id("site", &section.site),
        domain_id("device", &section.device),
        domain_id("volume", &section.volume),
    );
    let root = base.join(&section.root);
    let mut spec = PlaceSpec::new(root.clone(), id, nodes);
    spec.can_hold = section.can_hold;
    spec.offline_only = section.offline_only;
    spec.check_age_ms = check_age_ms;
    spec.seal_key = section.seal_key.as_ref().map(|key| base.join(key));
    spec.seal_escrow = section.seal_escrow.as_ref().map(|bundle| base.join(bundle));
    let info = PlaceInfo {
        name: section.name.clone(),
        id,
        root,
        remote: section.kind == PlaceKind::S3,
        site: section.site.clone(),
        device: section.device.clone(),
        volume: section.volume.clone(),
    };
    Ok((spec, info))
}

/// The `[api]` section's settings, with its paths below `base`.
fn api_settings(base: &Path, section: &ApiSection) -> ApiSettings {
    let join = |paths: &[PathBuf]| paths.iter().map(|path| base.join(path)).collect();
    ApiSettings {
        socket: section.socket.as_ref().map(|path| base.join(path)),
        port: section.port,
        token_file: section.token_file.as_ref().map(|path| base.join(path)),
        offer_roots: join(&section.offer_roots),
        fetch_roots: join(&section.fetch_roots),
        read_only: section.read_only,
        certificate_key: section.certificate_key.as_ref().map(|path| base.join(path)),
        retention: section
            .retention
            .iter()
            .filter_map(|rule| {
                let (key, value) = rule.label.split_once('=')?;
                Some((key.to_owned(), value.to_owned(), rule.days))
            })
            .collect(),
    }
}

/// How an adopted tree is read: the file's values over the usual ones.
fn adopt_of(section: &AdoptSection) -> AdoptConfig {
    let suffix = section
        .manifest_suffix
        .as_deref()
        .unwrap_or(".manifest.json");
    let method = section.foreign_digest_method.as_deref().unwrap_or("sender");
    let mut config = AdoptConfig::new(suffix, method);
    config
        .foreign_digest_pointer
        .clone_from(&section.foreign_digest_pointer);
    config
        .whole_digest_pointer
        .clone_from(&section.whole_digest_pointer);
    if let Some(skipped) = &section.skipped_folders {
        config.skipped_folders.clone_from(skipped);
    }
    config
}

/// Names that do not fit together: no place, a name or UUID twice, a device at two sites, a
/// volume on two devices.
fn problems_of(file: &FileConfig) -> Vec<String> {
    let mut problems = Vec::new();
    if file.places.is_empty() {
        problems.push("no [[place]] given".to_owned());
    }
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for place in &file.places {
        if !names.insert(place.name.as_str()) {
            problems.push(format!("place name {:?} given twice", place.name));
        }
        if !ids.insert(place.id.to_ascii_lowercase().replace('-', "")) {
            problems.push(format!("place id {:?} given twice", place.id));
        }
    }
    problems.extend(tree_problems(&file.places));
    problems
}

/// A device named at two sites, or a volume on two devices.
fn tree_problems(places: &[PlaceSection]) -> Vec<String> {
    let mut problems = Vec::new();
    for (position, place) in places.iter().enumerate() {
        let earlier = places.iter().take(position);
        for other in earlier {
            if other.device == place.device && other.site != place.site {
                problems.push(format!("device {:?} is at two sites", place.device));
            }
            if other.volume == place.volume && other.device != place.device {
                problems.push(format!("volume {:?} is on two devices", place.volume));
            }
        }
    }
    problems
}

/// What `smriti verify` finds beyond reading the file: the core's check of the settings, and
/// place folders that cannot be seen.
pub fn deeper_problems(loaded: &Loaded) -> (Vec<String>, Vec<String>) {
    let mut problems = Vec::new();
    if let Err(found) = Settings::check(&loaded.engine.settings) {
        problems.extend(found.iter().map(|problem| format!("settings: {problem:?}")));
    }
    let notes = loaded
        .places
        .iter()
        .filter(|place| !place.remote && !place.root.is_dir())
        .map(|place| {
            let root = place.root.display();
            format!(
                "place {:?}: folder {root} not there yet (made at first use)",
                place.name
            )
        })
        .collect();
    (problems, notes)
}
