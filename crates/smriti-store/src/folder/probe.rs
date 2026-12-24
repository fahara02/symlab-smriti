//! Measuring what a folder place can do, with small files in its temporary folder that are
//! removed again: reflink, no-replace rename, folder fsync, cache advice and the cost of fsync.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;

use super::{FolderPlace, os};
use crate::error::PlaceError;
use crate::place::{Capabilities, Capability, CreatedBy, FsyncCost, Place};

/// Bytes of each probe write: one page, the unit an fsync of a small file costs.
const PROBE_BYTES: usize = 4_096;
/// Most timed writes, whatever the limits say.
const PROBE_SAMPLES_MAX: u32 = 64;

/// Measures the place.
pub fn probe(place: &FolderPlace) -> Result<Capabilities, PlaceError> {
    let source_path = place.temp_path();
    let mut source = create(&source_path)?;
    let fsync_cost = time_fsyncs(place, &mut source);
    let reflink = probe_reflink(place, &source);
    let cache_drop_advice = yes_if(os::advise_cache_drop(&source));
    drop(source);
    let rename_no_replace = probe_rename(place, &source_path);
    let directory_sync = if os::directory_sync_possible() {
        yes_if(os::sync_directory(&place.temp_folder()).is_ok())
    } else {
        Capability::No
    };
    Ok(Capabilities {
        reflink,
        rename_no_replace,
        directory_sync,
        cache_drop_advice,
        fsync_cost: fsync_cost?,
    })
}

fn create(path: &Path) -> Result<File, PlaceError> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(PlaceError::io("create probe file"))
}

fn yes_if(holds: bool) -> Capability {
    if holds {
        Capability::Yes
    } else {
        Capability::No
    }
}

/// Writes a page and fsyncs it, several times, timing each on the place's clock.
fn time_fsyncs(place: &FolderPlace, file: &mut File) -> Result<FsyncCost, PlaceError> {
    let samples = place
        .setup
        .limits
        .probe_fsync_samples
        .clamp(1, PROBE_SAMPLES_MAX);
    let page = [0x5a_u8; PROBE_BYTES];
    let mut times: Vec<u64> = Vec::new();
    for _sample in 0..samples {
        let start = place.now();
        file.write_all(&page)
            .map_err(PlaceError::io("probe write"))?;
        file.sync_all().map_err(PlaceError::io("probe fsync"))?;
        times.push(place.now().0.saturating_sub(start.0));
    }
    times.sort_unstable();
    let middle = times.len().checked_div(2).unwrap_or(0);
    Ok(FsyncCost {
        samples,
        min_ns: times.first().copied().unwrap_or(0),
        median_ns: times.get(middle).copied().unwrap_or(0),
        max_ns: times.last().copied().unwrap_or(0),
    })
}

/// Tries one reflink of the probe file.
fn probe_reflink(place: &FolderPlace, source: &File) -> Capability {
    let path = place.temp_path();
    let Ok(target) = create(&path) else {
        return Capability::Unknown;
    };
    let result = os::reflink(&target, source);
    drop(target);
    let _left_for_sweep = fs::remove_file(&path);
    yes_if(result.is_ok())
}

/// Renames the probe file to a fresh name and says which way the place renames.
fn probe_rename(place: &FolderPlace, source_path: &Path) -> Capability {
    let renamed = place.temp_path();
    let capability = match os::rename_no_replace(source_path, &renamed) {
        Ok(CreatedBy::RenameNoReplace) => Capability::Yes,
        Ok(CreatedBy::LinkThenUnlink | CreatedBy::ConditionalCreate) => Capability::No,
        Err(_error) => Capability::Unknown,
    };
    let _left_for_sweep = fs::remove_file(&renamed);
    let _left_for_sweep = fs::remove_file(source_path);
    capability
}
