//! The entries of the index: how a record and its labels lie in one entry's value, and the
//! walk that merges the table in memory with the run on disk in id order.

use std::collections::btree_map::Range;
use std::iter::Peekable;

use smriti_core::{Decode, DecodeError, Decoder, Encode, Encoder, Label, ObjectId, ObjectRecord};

use crate::index::Run;
use crate::pages;

/// A walk through the run's pages in order, one page in memory at a time, read directly
/// (not through the cache, so a scan does not push out the pages lookups use).
pub(crate) struct RunCursor<'a> {
    run: &'a Run,
    page: usize,
    payload: Vec<u8>,
    at: usize,
    after: Option<ObjectId>,
}

impl<'a> RunCursor<'a> {
    pub(crate) fn new(run: &'a Run, after: Option<ObjectId>) -> RunCursor<'a> {
        let page = after.map_or(0, |after| {
            run.pages
                .partition_point(|page| page.first <= after)
                .saturating_sub(1)
        });
        RunCursor {
            run,
            page,
            payload: Vec::new(),
            at: 0,
            after,
        }
    }

    /// The next entry after the cursor's start, loading pages as needed.
    pub(crate) fn next_entry(&mut self) -> Option<Result<(ObjectId, Vec<u8>), DecodeError>> {
        loop {
            match pages::entry_at(&self.payload, self.at) {
                Some(Ok((id, record, next))) => {
                    self.at = next;
                    if self.after.is_some_and(|after| id <= after) {
                        continue;
                    }
                    return Some(Ok((id, record.to_vec())));
                }
                Some(Err(_damaged)) => return Some(Err(DecodeError::Truncated)),
                None => {}
            }
            let page = self.run.pages.get(self.page)?;
            self.page = self.page.saturating_add(1);
            self.at = 0;
            match pages::read_page(&self.run.file, page) {
                Ok(payload) => self.payload = payload,
                Err(_damaged) => return Some(Err(DecodeError::Truncated)),
            }
        }
    }
}

/// The table in memory and the run, merged in id order; the table wins for the same id.
pub(crate) struct Merged<'a> {
    pub(crate) memory: Peekable<Range<'a, ObjectId, Box<[u8]>>>,
    pub(crate) disk: Option<RunCursor<'a>>,
    pub(crate) disk_next: Option<(ObjectId, Vec<u8>)>,
}

impl Iterator for Merged<'_> {
    type Item = Result<(ObjectId, Vec<u8>), DecodeError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.disk_next.is_none() {
            if let Some(next) = self.disk.as_mut().and_then(RunCursor::next_entry) {
                match next {
                    Ok(entry) => self.disk_next = Some(entry),
                    Err(error) => return Some(Err(error)),
                }
            }
        }
        let memory_id = self.memory.peek().map(|(id, _)| **id);
        let disk_id = self.disk_next.as_ref().map(|(id, _)| *id);
        match (memory_id, disk_id) {
            (Some(memory), Some(disk)) if disk < memory => self.disk_next.take().map(Ok),
            (Some(memory), disk) => {
                if disk == Some(memory) {
                    self.disk_next = None;
                }
                self.memory
                    .next()
                    .map(|(id, stored)| Ok((*id, stored.to_vec())))
            }
            (None, Some(_)) => self.disk_next.take().map(Ok),
            (None, None) => None,
        }
    }
}

/// An entry's value: the record's length (4 bytes, 0 when not accepted), the record, then the
/// labels' canonical list (nothing when there are none).
pub(crate) fn pack(record: Option<&[u8]>, labels: &[u8]) -> Box<[u8]> {
    let record = record.unwrap_or_default();
    let length = u32::try_from(record.len()).unwrap_or(u32::MAX);
    let mut value = Vec::with_capacity(
        4_usize
            .saturating_add(record.len())
            .saturating_add(labels.len()),
    );
    value.extend_from_slice(&length.to_le_bytes());
    value.extend_from_slice(record);
    value.extend_from_slice(labels);
    value.into_boxed_slice()
}

/// An entry's record (empty when not accepted) and labels' bytes (empty when none).
pub(crate) fn unpack(value: &[u8]) -> Result<(&[u8], &[u8]), DecodeError> {
    let (length, rest) = value
        .split_first_chunk::<4>()
        .ok_or(DecodeError::Truncated)?;
    let length =
        usize::try_from(u32::from_le_bytes(*length)).map_err(|_big| DecodeError::Truncated)?;
    let record = rest.get(..length).ok_or(DecodeError::Truncated)?;
    let labels = rest.get(length..).ok_or(DecodeError::Truncated)?;
    Ok((record, labels))
}

/// Labels' canonical list without the encoding's version; nothing for no labels.
pub(crate) fn encode_labels(labels: &[Label]) -> Vec<u8> {
    if labels.is_empty() {
        return Vec::new();
    }
    let mut out = Encoder::new();
    out.list(labels);
    without_version(out.bytes()).to_vec()
}

/// Labels read back from their stored bytes.
pub(crate) fn decode_labels(bytes: &[u8]) -> Result<Vec<Label>, DecodeError> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    let mut input = Decoder::new(bytes);
    let labels = input.list()?;
    input.finish()?;
    Ok(labels)
}

/// Encoded bytes without the encoding's version at their start.
pub(crate) fn without_version(bytes: &[u8]) -> &[u8] {
    let version_bytes = Encoder::new().bytes().len();
    bytes.get(version_bytes..).unwrap_or_default()
}

/// A record's canonical bytes, without the encoding's version.
pub(crate) fn encode_record(record: &ObjectRecord) -> Box<[u8]> {
    let version_bytes = Encoder::new().bytes().len();
    let mut out = Encoder::new();
    record.encode(&mut out);
    out.bytes().get(version_bytes..).unwrap_or_default().into()
}

/// Reads a record's canonical bytes back, refusing anything else.
pub(crate) fn decode_record(bytes: &[u8]) -> Result<ObjectRecord, DecodeError> {
    let mut input = Decoder::new(bytes);
    let record = ObjectRecord::decode(&mut input)?;
    input.finish()?;
    Ok(record)
}
