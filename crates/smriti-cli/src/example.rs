//! `smriti init <config>`: writes a commented example configuration with new UUIDs. An existing
//! file is never written over.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use crate::ids::{new_uuid, place_text};
use crate::out::{self, CliError, EXIT_OK};

/// The example, with `{writer}`, `{one}`, `{two}` and `{three}` for the UUIDs.
const EXAMPLE: &str = r#"# Smriti configuration. Relative paths are read from this file's folder.

# The engine's own folder: its run counter and the index file.
home = "smriti-home"
# The engine's own UUID: the journal records it writes carry it. Keep it once chosen.
writer = "{writer}"

# How an adopted tree is read: <tree>/<source>/<group>/<file>, with <file><suffix> beside it.
[adopt]
manifest_suffix = ".manifest.json"
# The name the sender's own hash is kept under, and where the manifest states it.
foreign_digest_method = "sender"
# foreign_digest_pointer = "/content_sha256"
# A whole-file SHA-256 stated by the manifest, compared with the computed one.
# whole_digest_pointer = "/file_sha256"
skipped_folders = ["_incoming", "_journal", "_status", "_bin"]

# The core's settings; every one is optional and has a default.
[settings]
# Copies each object should have, counted once per device.
copies_target = 3
count_level = "device"
# A removal needs this many other checked copies on distinct devices, and of them this many
# at another site. Never fewer than 2 and 1.
removal_devices_min = 2
removal_other_sites_min = 1

# The places. A folder that is not a place yet is made one, with this UUID, at first use.
# site, device and volume say what fails together; a striped box is one device.
[[place]]
name = "one"
root = "places/one"
id = "{one}"
site = "north"
device = "disk-a"
volume = "disk-a-1"
can_hold = true
offline_only = false
# The longest time between two checks of a copy here.
check_age_days = 30

[[place]]
name = "two"
root = "places/two"
id = "{two}"
site = "north"
device = "disk-b"
volume = "disk-b-1"

[[place]]
name = "three"
root = "places/three"
id = "{three}"
site = "south"
device = "disk-c"
volume = "disk-c-1"
"#;

/// Writes the example at `path`, unless a file is there.
pub fn init(path: &Path) -> Result<u8, CliError> {
    let text = EXAMPLE
        .replace("{writer}", &place_text(new_uuid("writer")))
        .replace("{one}", &place_text(new_uuid("one")))
        .replace("{two}", &place_text(new_uuid("two")))
        .replace("{three}", &place_text(new_uuid("three")));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| CliError::failed(format!("cannot create {}: {error}", path.display())))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| CliError::failed(format!("cannot write {}: {error}", path.display())))?;
    let shown = path.display();
    out::line(&format!(
        "wrote {shown}; edit it, then run: smriti --config {shown} verify"
    ));
    Ok(EXIT_OK)
}
