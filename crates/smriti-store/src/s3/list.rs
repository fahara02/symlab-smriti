//! The listing of an S3-compatible place in the same order as a folder's: component-wise byte
//! order. A store lists whole names in byte order, where `a-b` comes before `a/c`, so the walk
//! goes one level at a time (`delimiter=/`), pages through that level, sorts its names, and
//! goes down depth first with an explicit stack. At most one level's names per depth are held.

use std::ops::ControlFlow;

use super::S3Place;
use super::request::{Call, success_text};
use crate::error::{PlaceError, RemoteFault};
use crate::key::{Key, Prefix, check_component};
use crate::place::{ListEnd, Listed};
use crate::remote::xml;

/// One name of a level: a file with its size, or a folder below.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Entry {
    /// An object.
    File(String, u64),
    /// A common prefix.
    Folder(String),
}

impl Entry {
    fn sort_key(&self) -> (&[u8], u8) {
        match self {
            Entry::File(name, _size) => (name.as_bytes(), 0),
            Entry::Folder(name) => (name.as_bytes(), 1),
        }
    }
}

/// A level being walked: the key text above it and its sorted names, next first.
struct Level {
    above: String,
    entries: std::vec::IntoIter<Entry>,
}

/// Calls `visit` for every key under `prefix` in component-wise byte order.
pub fn list(
    place: &S3Place,
    prefix: &Prefix,
    visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
) -> Result<ListEnd, PlaceError> {
    let mut count: u64 = 0;
    let first = read_level(place, prefix.as_str())?;
    let mut stack = vec![Level {
        above: prefix.as_str().to_owned(),
        entries: first.into_iter(),
    }];
    while let Some(level) = stack.last_mut() {
        let Some(entry) = level.entries.next() else {
            let _done = stack.pop();
            continue;
        };
        let above = level.above.clone();
        match entry {
            Entry::File(name, size) => {
                let key = Key::new(&join(&above, &name))?;
                count = count.saturating_add(1);
                if visit(Listed { key, size }).is_break() {
                    return Ok(ListEnd::Stopped { count });
                }
            }
            Entry::Folder(name) => {
                let below = join(&above, &name);
                let entries = read_level(place, &below)?.into_iter();
                stack.push(Level {
                    above: below,
                    entries,
                });
            }
        }
    }
    Ok(ListEnd::Complete { count })
}

fn join(above: &str, name: &str) -> String {
    if above.is_empty() {
        name.to_owned()
    } else {
        format!("{above}/{name}")
    }
}

/// Every name of one level, paged, sorted, bounded. Names that are not key components
/// (the bookkeeping folder, names written by others) are left out.
fn read_level(place: &S3Place, above: &str) -> Result<Vec<Entry>, PlaceError> {
    let level_prefix = if above.is_empty() {
        place.under_root("")
    } else {
        format!("{}/", place.object_name(&Key::new(above)?))
    };
    let level_prefix = level_prefix.trim_start_matches('/').to_owned();
    let mut entries = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let page = read_page(place, &level_prefix, token.as_deref())?;
        for entry in page.entries {
            push_bounded(place, &mut entries, entry)?;
        }
        token = page.next;
        if token.is_none() {
            break;
        }
    }
    entries.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    Ok(entries)
}

fn push_bounded(place: &S3Place, entries: &mut Vec<Entry>, entry: Entry) -> Result<(), PlaceError> {
    let bound = place.setup.limits.entries_per_level_max;
    if u32::try_from(entries.len()).unwrap_or(u32::MAX) >= bound {
        return Err(PlaceError::DirectoryTooLarge { entries_max: bound });
    }
    entries.push(entry);
    Ok(())
}

/// One page of a level: its names and the token of the next page.
struct Page {
    entries: Vec<Entry>,
    next: Option<String>,
}

fn read_page(place: &S3Place, level_prefix: &str, token: Option<&str>) -> Result<Page, PlaceError> {
    let page_keys = place.setup.limits.page_keys.to_string();
    let mut query: Vec<(&str, &str)> = vec![
        ("list-type", "2"),
        ("delimiter", "/"),
        ("prefix", level_prefix),
        ("max-keys", &page_keys),
    ];
    if let Some(token) = token {
        query.push(("continuation-token", token));
    }
    let response = place.client.call(Call::bare("GET", None, &query))?;
    let text = success_text(response)?;
    let mut entries = Vec::new();
    for block in xml::texts(&text, "Contents") {
        let name = xml::first(block, "Key").unwrap_or_default();
        let size = xml::first(block, "Size")
            .and_then(|size| size.parse::<u64>().ok())
            .ok_or(PlaceError::Remote(RemoteFault::MalformedResponse))?;
        if let Some(short) = short_name(&name, level_prefix, false) {
            entries.push(Entry::File(short, size));
        }
    }
    for block in xml::texts(&text, "CommonPrefixes") {
        let name = xml::first(block, "Prefix").unwrap_or_default();
        if let Some(short) = short_name(&name, level_prefix, true) {
            entries.push(Entry::Folder(short));
        }
    }
    let truncated = xml::first(&text, "IsTruncated").as_deref() == Some("true");
    let next = xml::first(&text, "NextContinuationToken").filter(|_token| truncated);
    Ok(Page { entries, next })
}

/// The name below `level_prefix`, if it is a valid key component.
fn short_name(full: &str, level_prefix: &str, folder: bool) -> Option<String> {
    let rest = full.strip_prefix(level_prefix)?;
    let rest = if folder {
        rest.strip_suffix('/')?
    } else {
        rest
    };
    check_component(rest).ok()?;
    Some(rest.to_owned())
}
