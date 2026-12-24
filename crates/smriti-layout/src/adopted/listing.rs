//! Rebuilding the list of an adopted tree from its files alone: one line per thing found, in the
//! walk's order, streamed to a writer. The same tree gives the same bytes on every run.
//!
//! ```text
//! smriti-adopted-listing 1
//! object <source>/<group>/<file> <sha256> <size> manifest=<…> whole=<…>
//!        foreign=<method>:<value>|- check=<…>        (one line in the listing)
//! orphan <path>
//! skip <path> <reason>
//! end objects=<n> bytes=<n> orphans=<n> skipped=<n>
//! ```
//!
//! Paths and values are percent-encoded, so every field is one word.

use std::io::Write;
use std::ops::ControlFlow;
use std::path::Path;

use super::{
    AdoptConfig, AdoptSummary, AdoptedEntry, DigestCheck, ForeignCheck, ForeignDigestChecker,
    Found, ManifestRead, SkipReason, adopt,
};
use crate::error::LayoutError;
use crate::native::manifest::percent_encode;

/// The first line of every adopted listing; the number is the format's version.
pub const ADOPTED_LISTING_HEADER: &str = "smriti-adopted-listing 1";

/// Walks the tree at `root` and writes its listing to `out`.
pub fn write_adopted_listing(
    root: &Path,
    config: &AdoptConfig,
    checker: Option<&dyn ForeignDigestChecker>,
    out: &mut dyn Write,
) -> Result<AdoptSummary, LayoutError> {
    writeln!(out, "{ADOPTED_LISTING_HEADER}").map_err(LayoutError::io("write listing"))?;
    let mut failure: Option<std::io::Error> = None;
    let mut visit = |found: Found| match writeln!(out, "{}", line_of(&found)) {
        Ok(()) => ControlFlow::Continue(()),
        Err(error) => {
            failure = Some(error);
            ControlFlow::Break(())
        }
    };
    let summary = adopt(root, config, checker, &mut visit)?;
    if let Some(error) = failure {
        return Err(LayoutError::Io {
            operation: "write listing",
            error,
        });
    }
    let totals = format!(
        "end objects={} bytes={} orphans={} skipped={}",
        summary.objects, summary.bytes, summary.orphans, summary.skipped
    );
    writeln!(out, "{totals}").map_err(LayoutError::io("write listing"))?;
    Ok(summary)
}

/// The listing line of one thing found.
pub fn line_of(found: &Found) -> String {
    match found {
        Found::Object(entry) => object_line(entry),
        Found::OrphanManifest { path } => format!("orphan {}", percent_encode(path)),
        Found::Skipped { path, reason } => {
            format!("skip {} {}", percent_encode(path), skip_word(*reason))
        }
    }
}

fn object_line(entry: &AdoptedEntry) -> String {
    let path = format!("{}/{}/{}", entry.source, entry.group, entry.file);
    let foreign = entry.foreign.as_ref().map_or_else(
        || "-".to_owned(),
        |digest| {
            format!(
                "{}:{}",
                percent_encode(&digest.method),
                percent_encode(&digest.value)
            )
        },
    );
    format!(
        "object {} {} {} manifest={} whole={} foreign={foreign} check={}",
        percent_encode(&path),
        entry.id,
        entry.size,
        manifest_word(entry.manifest),
        digest_word(entry.stated_whole),
        check_word(&entry.foreign_check),
    )
}

fn manifest_word(read: ManifestRead) -> &'static str {
    match read {
        ManifestRead::Read => "read",
        ManifestRead::Missing => "missing",
        ManifestRead::TooLarge => "too-large",
        ManifestRead::NotJson => "not-json",
        ManifestRead::Unreadable => "unreadable",
    }
}

fn digest_word(check: DigestCheck) -> &'static str {
    match check {
        DigestCheck::NotStated => "not-stated",
        DigestCheck::Matches => "matches",
        DigestCheck::Differs => "differs",
    }
}

fn check_word(check: &ForeignCheck) -> String {
    match check {
        ForeignCheck::NotChecked => "not-checked".to_owned(),
        ForeignCheck::Matches => "matches".to_owned(),
        ForeignCheck::Differs => "differs".to_owned(),
        ForeignCheck::Failed(reason) => format!("failed:{}", percent_encode(reason)),
    }
}

fn skip_word(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::NotData => "not-data",
        SkipReason::NotInAGroup => "not-in-a-group",
        SkipReason::FolderInGroup => "folder-in-group",
        SkipReason::Link => "link",
        SkipReason::Special => "special",
        SkipReason::NameNotUtf8 => "name-not-utf8",
        SkipReason::Unreadable => "unreadable",
    }
}
