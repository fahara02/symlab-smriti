//! An invented tree in the adopted shape, from a seed: files of seeded sizes, a JSON manifest
//! beside each, the non-data folders, and (on request) one of each anomaly the adapter must
//! report. All names and content are invented. Also the checker for the invented sender method.

use std::fs;
use std::io::{self, Read};
use std::path::Path;

use smriti_store::{sha256_bytes, to_hex};

use crate::adopted::{AdoptConfig, ForeignDigestChecker};

/// The manifest suffix of invented trees.
pub const INVENTED_SUFFIX: &str = ".manifest.json";
/// The invented sender method: SHA-256 of the bytes after the first [`HEADER_BYTES`].
pub const INVENTED_METHOD: &str = "after-header-sha256";
/// Bytes the invented method leaves out at the start of a file, as a "header".
pub const HEADER_BYTES: usize = 16;
/// Smallest and largest power of two of the usual file sizes: 16 bytes to 16 KiB.
const SIZE_EXPONENT_MIN: u32 = 4;
const SIZE_EXPONENT_SPAN: u64 = 10;
/// One file in this many is large: 256 to 512 KiB.
const LARGE_ONE_IN: u64 = 2_000;
const LARGE_BYTES_MIN: u64 = 262_144;

/// What to generate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TreeSpec {
    /// The seed: the same seed gives the same tree, byte for byte.
    pub seed: u64,
    /// Data files to write (each with a manifest, unless an anomaly says otherwise).
    pub files: u32,
    /// Source folders.
    pub sources: u32,
    /// Most files in one group; each group has 1 to this many.
    pub group_files_max: u32,
    /// Whether to add one of each anomaly.
    pub anomalies: bool,
}

/// What was generated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeSummary {
    /// Data files written in groups.
    pub files: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Groups made.
    pub groups: u64,
}

/// The configuration that reads invented trees: suffix, method and the two pointers.
pub fn invented_config() -> AdoptConfig {
    let mut config = AdoptConfig::new(INVENTED_SUFFIX, INVENTED_METHOD);
    config.foreign_digest_pointer = Some("/content_sha256".to_owned());
    config.whole_digest_pointer = Some("/file_sha256".to_owned());
    config
}

/// A seeded generator of numbers (SplitMix64): small, fast, the same on every platform.
#[derive(Clone, Copy, Debug)]
pub struct Seeded(u64);

impl Seeded {
    /// A generator from `seed`.
    pub fn new(seed: u64) -> Seeded {
        Seeded(seed)
    }

    /// The next number.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A number below `bound` (zero when `bound` is zero).
    pub fn below(&mut self, bound: u64) -> u64 {
        self.next_u64().checked_rem(bound).unwrap_or(0)
    }
}

/// Writes the tree described by `spec` into the existing folder `root`.
pub fn generate_tree(root: &Path, spec: &TreeSpec) -> io::Result<TreeSummary> {
    let mut seeded = Seeded::new(spec.seed);
    let mut summary = TreeSummary::default();
    let mut index: u64 = 0;
    let files = u64::from(spec.files);
    while index < files {
        let source = format!(
            "source-{:02}",
            summary
                .groups
                .checked_rem(u64::from(spec.sources.max(1)))
                .unwrap_or(0)
        );
        let group = format!("group-{:06}", summary.groups);
        let folder = root.join(&source).join(&group);
        fs::create_dir_all(&folder)?;
        let in_group = seeded
            .below(u64::from(spec.group_files_max.max(1)))
            .saturating_add(1);
        let count = in_group.min(files.saturating_sub(index));
        for position in 0..count {
            let item = Item {
                folder: &folder,
                source: &source,
                position,
                index,
            };
            summary.bytes = summary
                .bytes
                .saturating_add(write_item(&item, &mut seeded, spec)?);
            index = index.saturating_add(1);
        }
        summary.files = index;
        summary.groups = summary.groups.saturating_add(1);
    }
    write_non_data(root)?;
    if spec.anomalies {
        write_strays(root)?;
    }
    Ok(summary)
}

/// One file to write.
struct Item<'a> {
    folder: &'a Path,
    source: &'a str,
    position: u64,
    index: u64,
}

/// Writes one data file and its manifest; returns the file's size.
fn write_item(item: &Item<'_>, seeded: &mut Seeded, spec: &TreeSpec) -> io::Result<u64> {
    let size = draw_size(seeded);
    let content = draw_content(seeded, size);
    let name = format!("item-{:04}.dat", item.position);
    fs::write(item.folder.join(&name), &content)?;
    let anomaly = if spec.anomalies { item.index } else { u64::MAX };
    let manifest_path = item.folder.join(format!("{name}{INVENTED_SUFFIX}"));
    match anomaly {
        1 => {}
        4 => fs::write(manifest_path, b"{ this is not json")?,
        _usual => {
            let text = manifest_text(&name, item, &content, anomaly);
            fs::write(manifest_path, text)?;
        }
    }
    Ok(u64::try_from(content.len()).unwrap_or(u64::MAX))
}

/// The manifest of one file. Index 2 states a wrong whole-file hash, index 3 a wrong sender hash.
fn manifest_text(name: &str, item: &Item<'_>, content: &[u8], anomaly: u64) -> String {
    let mut whole = to_hex(&sha256_bytes(content));
    let mut sender = to_hex(&sha256_bytes(
        content.get(HEADER_BYTES..).unwrap_or_default(),
    ));
    if anomaly == 2 {
        whole = to_hex(&sha256_bytes(b"other bytes"));
    }
    if anomaly == 3 {
        sender = to_hex(&sha256_bytes(b"other content"));
    }
    let value = serde_json::json!({
        "schema": "invented-sidecar-1",
        "file": name,
        "size": content.len(),
        "file_sha256": whole,
        "content_sha256": sender,
        "sender": item.source,
        "received_sequence": item.index,
    });
    value.to_string()
}

fn draw_size(seeded: &mut Seeded) -> u64 {
    if seeded.below(LARGE_ONE_IN) == 0 {
        return LARGE_BYTES_MIN.saturating_add(seeded.below(LARGE_BYTES_MIN));
    }
    let exponent = SIZE_EXPONENT_MIN
        .saturating_add(u32::try_from(seeded.below(SIZE_EXPONENT_SPAN)).unwrap_or(0));
    let low = 1_u64.checked_shl(exponent).unwrap_or(1);
    low.saturating_add(seeded.below(low))
}

fn draw_content(seeded: &mut Seeded, size: u64) -> Vec<u8> {
    let length = usize::try_from(size).unwrap_or(0);
    let mut content = Vec::with_capacity(length);
    while content.len() < length {
        let word = seeded.next_u64().to_le_bytes();
        let room = length.saturating_sub(content.len()).min(word.len());
        content.extend_from_slice(word.get(..room).unwrap_or_default());
    }
    content
}

/// The non-data folders, each with something inside that must never be adopted.
fn write_non_data(root: &Path) -> io::Result<()> {
    let files: [(&str, &[u8]); 5] = [
        ("_incoming/batch-0001/item-0000.dat", b"waiting for intake"),
        ("_incoming/batch-0001/item-0000.dat.manifest.json", b"{}"),
        ("_journal/2026-01-01.jsonl", b"{\"record\":1}\n"),
        ("_status/helper.txt", b"ok\n"),
        ("_bin/helper", b"not a program"),
    ];
    for (path, bytes) in files {
        let full = root.join(path);
        if let Some(folder) = full.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(full, bytes)?;
    }
    Ok(())
}

/// One stray of each kind: an orphan manifest, a file outside a group, a folder in a group.
fn write_strays(root: &Path) -> io::Result<()> {
    let group = root.join("source-00").join("group-000000");
    fs::write(group.join(format!("ghost.dat{INVENTED_SUFFIX}")), b"{}")?;
    fs::write(root.join("source-00").join("readme.txt"), b"stray")?;
    fs::write(root.join("stray-at-root.txt"), b"stray")?;
    fs::create_dir_all(group.join("nested"))?;
    fs::write(group.join("nested").join("deep.dat"), b"deep")?;
    Ok(())
}

/// The checker of the invented sender method.
#[derive(Clone, Copy, Debug, Default)]
pub struct InventedChecker;

impl ForeignDigestChecker for InventedChecker {
    fn method(&self) -> &str {
        INVENTED_METHOD
    }

    fn check(&self, file: &mut dyn Read, stated: &str) -> Result<bool, String> {
        let mut header = [0_u8; HEADER_BYTES];
        let mut filled: usize = 0;
        while filled < HEADER_BYTES {
            let room = header.get_mut(filled..).unwrap_or_default();
            match file.read(room).map_err(|error| error.to_string())? {
                0 => break,
                count => filled = filled.saturating_add(count),
            }
        }
        let (_size, digest) =
            smriti_store::sha256_of(file, 65_536).map_err(|error| error.to_string())?;
        Ok(to_hex(&digest) == stated.to_ascii_lowercase())
    }
}
