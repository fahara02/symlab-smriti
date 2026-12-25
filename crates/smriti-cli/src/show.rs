//! `smriti show <id or file>`: one object's record and copies, read from the places' journals
//! without writing anything. A file is named by the SHA-256 of its bytes.

use std::fs::File;
use std::path::Path;

use serde::Serialize;
use smriti_core::{CopyState, ObjectId, ObjectRecord, TimeMs, loss_chance, nines, valid_count};
use smriti_engine::{HostClock, SystemHostClock};

use crate::config::Loaded;
use crate::ids::{object_text, parse_object, place_text};
use crate::out::{self, CliError, EXIT_OK, bytes_text};
use crate::status::{json_error, read_index};

/// Bytes read at a time while hashing a file.
pub const HASH_BUFFER_BYTES: u32 = 65_536;

/// One copy as shown.
#[derive(Clone, Debug, Serialize)]
struct CopyLine {
    place: String,
    place_id: String,
    state: &'static str,
    at_ms: Option<u64>,
}

/// One object as shown.
#[derive(Clone, Debug, Serialize)]
struct ObjectView {
    object: String,
    size: u64,
    derived_from: Option<String>,
    withdrawn: bool,
    held: bool,
    foreign: Vec<(String, String)>,
    valid_copies: u64,
    loss_nines: u32,
    copies: Vec<CopyLine>,
    approved_removals: Vec<String>,
}

/// The name of a copy's state.
pub fn state_name(state: CopyState) -> &'static str {
    match state {
        CopyState::Verified { .. } => "verified",
        CopyState::Damaged { .. } => "damaged",
        CopyState::Missing { .. } => "missing",
        CopyState::SetAside => "set aside",
        CopyState::Removed => "removed",
    }
}

/// The object `target` names: 64 hexadecimal digits, or a file whose bytes are hashed.
pub fn object_named(target: &str) -> Result<ObjectId, CliError> {
    if let Some(object) = parse_object(target) {
        return Ok(object);
    }
    let path = Path::new(target);
    if !path.is_file() {
        return Err(CliError::usage(format!(
            "{target} is neither an object id (64 hex digits) nor a file"
        )));
    }
    Ok(ObjectId(hash_file(path)?.1))
}

/// The size and SHA-256 of the file at `path`.
pub fn hash_file(path: &Path) -> Result<(u64, [u8; 32]), CliError> {
    let cannot = |error: std::io::Error| {
        CliError::failed(format!("cannot read {}: {error}", path.display()))
    };
    let mut file = File::open(path).map_err(cannot)?;
    smriti_store::sha256_of(&mut file, HASH_BUFFER_BYTES).map_err(cannot)
}

/// `smriti show`.
pub fn show(loaded: &Loaded, target: &str, json: bool) -> Result<u8, CliError> {
    let object = object_named(target)?;
    let index = read_index(loaded)?;
    let record = index
        .record(object)
        .map_err(|error| CliError::failed(format!("index record: {error:?}")))?
        .ok_or_else(|| {
            CliError::failed(format!("no object {} in the index", object_text(object)))
        })?;
    let now = TimeMs(SystemHostClock::new().now_ms());
    let level = loaded.engine.settings.count_level;
    let view = ObjectView {
        valid_copies: valid_count(&record, index.places(), level, now),
        loss_nines: nines(loss_chance(&record, index.places(), now)),
        ..view_of(loaded, &record)
    };
    if json {
        out::json(&serde_json::to_value(&view).map_err(json_error)?);
    } else {
        show_view(&view);
    }
    Ok(EXIT_OK)
}

/// The record as shown, before the counts that need the place table.
fn view_of(loaded: &Loaded, record: &ObjectRecord) -> ObjectView {
    let copies = record
        .copies
        .iter()
        .map(|copy| CopyLine {
            place: loaded.place_name(copy.place),
            place_id: place_text(copy.place),
            state: state_name(copy.state),
            at_ms: copy.state.at().map(|at| at.0),
        })
        .collect();
    let foreign = record
        .foreign
        .iter()
        .map(|digest| {
            let value = String::from_utf8_lossy(&digest.value).into_owned();
            (digest.method.clone(), value)
        })
        .collect();
    ObjectView {
        object: object_text(record.object),
        size: record.size.0,
        derived_from: record.derived_from.map(object_text),
        withdrawn: record.withdrawn,
        held: record.held,
        foreign,
        valid_copies: 0,
        loss_nines: 0,
        copies,
        approved_removals: record
            .approvals
            .iter()
            .map(|place| loaded.place_name(*place))
            .collect(),
    }
}

/// Writes the view for a person.
fn show_view(view: &ObjectView) {
    out::line(&format!("object    {}", view.object));
    out::line(&format!(
        "size      {} ({} bytes)",
        bytes_text(view.size),
        view.size
    ));
    if let Some(origin) = &view.derived_from {
        out::line(&format!("from      {origin}"));
    }
    for (method, value) in &view.foreign {
        out::line(&format!("hash      {method} {value}"));
    }
    let flags = match (view.withdrawn, view.held) {
        (true, true) => "withdrawn, held",
        (true, false) => "withdrawn",
        (false, true) => "held",
        (false, false) => "none",
    };
    out::line(&format!("marks     {flags}"));
    out::line(&format!(
        "valid     {} copies; loss risk {} nines",
        view.valid_copies, view.loss_nines
    ));
    out::line("copies");
    for copy in &view.copies {
        let at = copy
            .at_ms
            .map_or_else(String::new, |at| format!(" at {at}"));
        out::line(&format!("  {:<10} {}{at}", copy.place, copy.state));
    }
    if !view.approved_removals.is_empty() {
        let places = view.approved_removals.join(", ");
        out::line(&format!("approved removals waiting: {places}"));
    }
}
