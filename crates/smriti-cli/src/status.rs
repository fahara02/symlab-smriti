//! `smriti status`: what the index holds, read from the places' journals without writing
//! anything: objects and bytes, copies by state, the places, checked copies by site and device,
//! the copy checked longest ago, objects below their target, and the core's loss-risk number,
//! which is shown and steers nothing.

use std::collections::BTreeMap;

use serde::Serialize;
use smriti_core::{
    CopyState, ObjectId, ObjectRecord, PartsPerBillion, PlaceId, TimeMs, expected_loss,
    loss_chance, nines, valid_count,
};
use smriti_engine::{HostClock, Index, SystemHostClock, rebuild_index};

use crate::config::Loaded;
use crate::ids::{object_text, place_text};
use crate::out::{self, CliError, EXIT_OK, bytes_text, days};

/// Copies by state.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct StateCounts {
    /// Read and hashed whole.
    pub verified: u64,
    /// Found with other bytes.
    pub damaged: u64,
    /// Not found.
    pub missing: u64,
    /// Damaged and moved aside.
    pub set_aside: u64,
    /// Removed by a decision.
    pub removed: u64,
}

impl StateCounts {
    /// Counts one copy.
    fn note(&mut self, state: CopyState) {
        let count = match state {
            CopyState::Verified { .. } => &mut self.verified,
            CopyState::Damaged { .. } => &mut self.damaged,
            CopyState::Missing { .. } => &mut self.missing,
            CopyState::SetAside => &mut self.set_aside,
            CopyState::Removed => &mut self.removed,
        };
        *count = count.saturating_add(1);
    }
}

/// One place as status shows it.
#[derive(Clone, Debug, Serialize)]
pub struct PlaceLine {
    /// Its name.
    pub name: String,
    /// Its UUID.
    pub id: String,
    /// Its site, device and volume names.
    pub site: String,
    /// Its device.
    pub device: String,
    /// Its volume.
    pub volume: String,
    /// Whether its folder can be seen.
    pub reachable: bool,
    /// Verified copies there.
    pub verified: u64,
}

/// The copy checked longest ago.
#[derive(Clone, Debug, Serialize)]
pub struct OldestCheck {
    /// The object.
    pub object: String,
    /// The place's name.
    pub place: String,
    /// When it was last read whole, in milliseconds since 1970.
    pub checked_at_ms: u64,
    /// Whole days since.
    pub age_days: u64,
}

/// The loss-risk number of the core, over every object.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Risk {
    /// The object most likely lost within a year.
    pub worst_object: Option<String>,
    /// Its chance as nines: 3 is one in a thousand, at most 9.
    pub worst_nines: u32,
    /// Bytes expected lost in a year, summed over objects.
    pub expected_loss_bytes_per_year: u64,
}

/// Everything status shows.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Census {
    /// Objects in the index.
    pub objects: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Copies by state.
    pub copies: StateCounts,
    /// The copies target.
    pub copies_target: u64,
    /// Objects with fewer valid copies than the target.
    pub below_target: u64,
    /// The places.
    pub places: Vec<PlaceLine>,
    /// Verified copies by site name.
    pub sites: BTreeMap<String, u64>,
    /// Verified copies by device name.
    pub devices: BTreeMap<String, u64>,
    /// The copy checked longest ago.
    pub oldest_check: Option<OldestCheck>,
    /// The loss-risk number.
    pub risk: Risk,
}

/// The census of `index` at `now`.
pub fn census(loaded: &Loaded, index: &Index, now: TimeMs) -> Result<Census, CliError> {
    let mut tally = Tally {
        loaded,
        index,
        now,
        census: Census {
            copies_target: loaded.engine.settings.copies_target,
            places: place_lines(loaded),
            ..Census::default()
        },
        oldest: None,
        worst: PartsPerBillion(0),
    };
    for object in index.objects() {
        let record = index
            .record(object)
            .map_err(|error| CliError::failed(format!("index record: {error:?}")))?
            .ok_or_else(|| CliError::failed("index lost a record"))?;
        tally.take(&record);
    }
    Ok(tally.finish())
}

/// A census being counted.
struct Tally<'a> {
    loaded: &'a Loaded,
    index: &'a Index,
    now: TimeMs,
    census: Census,
    oldest: Option<(TimeMs, ObjectId, PlaceId)>,
    worst: PartsPerBillion,
}

impl Tally<'_> {
    /// Counts one object.
    fn take(&mut self, record: &ObjectRecord) {
        let settings = &self.loaded.engine.settings;
        let census = &mut self.census;
        census.objects = census.objects.saturating_add(1);
        census.bytes = census.bytes.saturating_add(record.size.0);
        let valid = valid_count(record, self.index.places(), settings.count_level, self.now);
        if valid < settings.copies_target {
            census.below_target = census.below_target.saturating_add(1);
        }
        count_copies(census, self.loaded, record);
        self.oldest = older(self.oldest.take(), record);
        let chance = loss_chance(record, self.index.places(), self.now);
        let lost = expected_loss(record.size, chance).0;
        let risk = &mut census.risk;
        risk.expected_loss_bytes_per_year = risk.expected_loss_bytes_per_year.saturating_add(lost);
        if chance > self.worst || risk.worst_object.is_none() {
            self.worst = chance;
            risk.worst_object = Some(object_text(record.object));
        }
    }

    /// The census, with the worst chance and the oldest check written in.
    fn finish(self) -> Census {
        let Tally {
            loaded,
            now,
            mut census,
            oldest,
            worst,
            ..
        } = self;
        census.risk.worst_nines = nines(worst);
        census.oldest_check = oldest.map(|(at, object, place)| OldestCheck {
            object: object_text(object),
            place: loaded.place_name(place),
            checked_at_ms: at.0,
            age_days: days(now.0.saturating_sub(at.0)),
        });
        census
    }
}

/// The places of the configuration, with nothing counted yet.
fn place_lines(loaded: &Loaded) -> Vec<PlaceLine> {
    loaded
        .places
        .iter()
        .map(|place| PlaceLine {
            name: place.name.clone(),
            id: place_text(place.id),
            site: place.site.clone(),
            device: place.device.clone(),
            volume: place.volume.clone(),
            reachable: place.root.is_dir(),
            verified: 0,
        })
        .collect()
}

/// Counts the copies of one object by state, and verified ones by place, site and device.
fn count_copies(census: &mut Census, loaded: &Loaded, record: &ObjectRecord) {
    for copy in &record.copies {
        census.copies.note(copy.state);
        if !matches!(copy.state, CopyState::Verified { .. }) {
            continue;
        }
        let Some(position) = loaded
            .places
            .iter()
            .position(|place| place.id == copy.place)
        else {
            continue;
        };
        if let (Some(line), Some(place)) =
            (census.places.get_mut(position), loaded.places.get(position))
        {
            line.verified = line.verified.saturating_add(1);
            add_one(&mut census.sites, &place.site);
            add_one(&mut census.devices, &place.device);
        }
    }
}

/// Adds one to the count of `name`.
fn add_one(counts: &mut BTreeMap<String, u64>, name: &str) {
    let count = counts.entry(name.to_owned()).or_insert(0);
    *count = count.saturating_add(1);
}

/// The older of the copy checked longest ago so far and the oldest verified copy of `record`.
fn older(
    so_far: Option<(TimeMs, ObjectId, PlaceId)>,
    record: &ObjectRecord,
) -> Option<(TimeMs, ObjectId, PlaceId)> {
    let mine = record
        .copies
        .iter()
        .filter_map(|copy| match copy.state {
            CopyState::Verified { at } => Some((at, copy.place)),
            CopyState::Damaged { .. }
            | CopyState::Missing { .. }
            | CopyState::SetAside
            | CopyState::Removed => None,
        })
        .min();
    match (so_far, mine) {
        (Some(best), Some((at, _))) if best.0 <= at => Some(best),
        (_, Some((at, place))) => Some((at, record.object, place)),
        (best, None) => best,
    }
}

/// The index rebuilt from the journals of the places that can be seen now; nothing is written.
pub fn read_index(loaded: &Loaded) -> Result<Index, CliError> {
    let reachable = loaded.reachable();
    if reachable.is_empty() {
        return Err(CliError::failed(
            "no place folder can be seen; nothing to read (adopt or add first)",
        ));
    }
    rebuild_index(&reachable, &loaded.engine.settings)
        .map_err(CliError::engine("read the places' journals"))
}

/// `smriti status`.
pub fn status(loaded: &Loaded, json: bool) -> Result<u8, CliError> {
    let index = read_index(loaded)?;
    let now = TimeMs(SystemHostClock::new().now_ms());
    let census = census(loaded, &index, now)?;
    if json {
        out::json(&serde_json::to_value(&census).map_err(json_error)?);
    } else {
        show_census(&census);
    }
    Ok(EXIT_OK)
}

/// A JSON error as a command's error.
pub fn json_error(error: serde_json::Error) -> CliError {
    CliError::failed(format!("cannot make JSON: {error}"))
}

/// Writes the census for a person.
pub fn show_census(census: &Census) {
    let copies = census.copies;
    out::line(&format!(
        "objects   {} ({})",
        census.objects,
        bytes_text(census.bytes)
    ));
    out::line(&format!(
        "copies    verified {}, damaged {}, missing {}, set aside {}, removed {}",
        copies.verified, copies.damaged, copies.missing, copies.set_aside, copies.removed
    ));
    out::line(&format!(
        "target    {} copies; {} objects below it",
        census.copies_target, census.below_target
    ));
    out::line("places");
    for place in &census.places {
        let seen = if place.reachable {
            ""
        } else {
            "  (cannot be seen)"
        };
        out::line(&format!(
            "  {:<10} {:>6} verified  {}/{}/{}{seen}",
            place.name, place.verified, place.site, place.device, place.volume
        ));
    }
    show_domains(census);
    show_oldest_and_risk(census);
}

/// Writes the verified copies by site and by device.
fn show_domains(census: &Census) {
    let list = |counts: &BTreeMap<String, u64>| {
        counts
            .iter()
            .map(|(name, count)| format!("{name} {count}"))
            .collect::<Vec<String>>()
            .join(", ")
    };
    out::line(&format!("by site   {}", list(&census.sites)));
    out::line(&format!("by device {}", list(&census.devices)));
}

/// Writes the oldest check and the loss-risk number.
fn show_oldest_and_risk(census: &Census) {
    match &census.oldest_check {
        Some(oldest) => out::line(&format!(
            "oldest check  {} days ago: {} at {}",
            oldest.age_days, oldest.object, oldest.place
        )),
        None => out::line("oldest check  none"),
    }
    let risk = &census.risk;
    out::line(&format!(
        "loss risk     worst object {} nines; {} expected lost per year",
        risk.worst_nines,
        bytes_text(risk.expected_loss_bytes_per_year)
    ));
}
