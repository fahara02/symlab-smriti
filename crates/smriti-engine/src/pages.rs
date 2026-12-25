//! The pages of the index's sorted run on disk. A run is a file of pages; each page holds whole
//! entries (`object id`, `length`, `record bytes`) in id order and starts with its payload's
//! length and SHA-256, so a page torn or changed on disk is found when it is read and is never
//! trusted. The first id of every page is kept in memory (the sparse index); pages are read
//! through a cache with a fixed byte budget, the least recently used page leaving first.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::rc::Rc;

use smriti_core::ObjectId;
use smriti_store::sha256_bytes;

/// Bytes before a page's payload: its length (4) and its SHA-256 (32).
const PAGE_HEADER_BYTES: usize = 36;
/// Bytes before an entry's record: its object id (32) and the record's length (4).
const ENTRY_HEADER_BYTES: usize = 36;

/// Where one page lies, and its first id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRef {
    /// The first object id on the page.
    pub first: ObjectId,
    /// Where the page starts in the file.
    pub offset: u64,
    /// The length of its payload.
    pub length: u32,
}

/// Writes a run, page by page, from entries given in id order.
pub struct RunWriter {
    out: BufWriter<File>,
    offset: u64,
    page: Vec<u8>,
    first: Option<ObjectId>,
    pages: Vec<PageRef>,
    page_bytes: usize,
}

impl RunWriter {
    /// A new run file at `path`, with pages of about `page_bytes`.
    pub fn create(path: &Path, page_bytes: usize) -> io::Result<RunWriter> {
        Ok(RunWriter {
            out: BufWriter::new(File::create(path)?),
            offset: 0,
            page: Vec::with_capacity(page_bytes),
            first: None,
            pages: Vec::new(),
            page_bytes,
        })
    }

    /// Adds an entry; ids must come in increasing order.
    pub fn push(&mut self, object: ObjectId, record: &[u8]) -> io::Result<()> {
        let entry = ENTRY_HEADER_BYTES.saturating_add(record.len());
        if !self.page.is_empty() && self.page.len().saturating_add(entry) > self.page_bytes {
            self.close_page()?;
        }
        if self.first.is_none() {
            self.first = Some(object);
        }
        let length = u32::try_from(record.len()).map_err(|_long| invalid("record too long"))?;
        self.page.extend_from_slice(&object.0);
        self.page.extend_from_slice(&length.to_le_bytes());
        self.page.extend_from_slice(record);
        Ok(())
    }

    /// Writes the page being filled, with its length and hash first.
    fn close_page(&mut self) -> io::Result<()> {
        let Some(first) = self.first.take() else {
            return Ok(());
        };
        let length = u32::try_from(self.page.len()).map_err(|_long| invalid("page too long"))?;
        self.out.write_all(&length.to_le_bytes())?;
        self.out.write_all(&sha256_bytes(&self.page))?;
        self.out.write_all(&self.page)?;
        self.pages.push(PageRef {
            first,
            offset: self.offset,
            length,
        });
        let written =
            u64::try_from(PAGE_HEADER_BYTES.saturating_add(self.page.len())).unwrap_or(u64::MAX);
        self.offset = self.offset.saturating_add(written);
        self.page.clear();
        Ok(())
    }

    /// Writes the last page and returns the sparse index of the run.
    pub fn finish(mut self) -> io::Result<Vec<PageRef>> {
        self.close_page()?;
        self.out.flush()?;
        Ok(self.pages)
    }
}

/// Reads one page's payload and checks it against its header and hash.
pub fn read_page(file: &File, page: &PageRef) -> io::Result<Vec<u8>> {
    let mut reader = file;
    let _at = reader.seek(SeekFrom::Start(page.offset))?;
    let mut header = [0_u8; PAGE_HEADER_BYTES];
    reader.read_exact(&mut header)?;
    let (length, hash) = header.split_at(4);
    let length_bytes: [u8; 4] = length.try_into().map_err(|_short| invalid("header"))?;
    if u32::from_le_bytes(length_bytes) != page.length {
        return Err(invalid("page length differs"));
    }
    let mut payload = vec![0_u8; usize::try_from(page.length).unwrap_or(0)];
    reader.read_exact(&mut payload)?;
    if sha256_bytes(&payload).as_slice() != hash {
        return Err(invalid("page hash differs: torn or changed"));
    }
    Ok(payload)
}

/// The entry at `at` in a page's payload, and where the next one starts; none at the end.
pub fn entry_at(payload: &[u8], at: usize) -> Option<io::Result<(ObjectId, &[u8], usize)>> {
    if at >= payload.len() {
        return None;
    }
    Some(entry(payload, at).ok_or_else(|| invalid("entry cut short")))
}

fn entry(payload: &[u8], at: usize) -> Option<(ObjectId, &[u8], usize)> {
    let id: [u8; 32] = payload.get(at..at.checked_add(32)?)?.try_into().ok()?;
    let length_at = at.checked_add(32)?;
    let length: [u8; 4] = payload
        .get(length_at..length_at.checked_add(4)?)?
        .try_into()
        .ok()?;
    let start = length_at.checked_add(4)?;
    let end = start.checked_add(usize::try_from(u32::from_le_bytes(length)).ok()?)?;
    Some((ObjectId(id), payload.get(start..end)?, end))
}

/// The record of `object` in a page's payload, if it is there.
pub fn find_in(payload: &[u8], object: ObjectId) -> io::Result<Option<Vec<u8>>> {
    let mut at = 0;
    while let Some(found) = entry_at(payload, at) {
        let (id, record, next) = found?;
        if id == object {
            return Ok(Some(record.to_vec()));
        }
        if id > object {
            break;
        }
        at = next;
    }
    Ok(None)
}

/// Pages read lately, up to a byte budget; the least recently used leaves first.
#[derive(Debug, Default)]
pub struct PageCache {
    pages: BTreeMap<usize, (Rc<Vec<u8>>, u64)>,
    bytes: usize,
    budget: usize,
    clock: u64,
}

impl PageCache {
    /// An empty cache holding at most `budget` bytes of pages.
    pub fn new(budget: usize) -> PageCache {
        PageCache {
            budget,
            ..PageCache::default()
        }
    }

    /// Page `number`, from the cache or loaded by `load`.
    pub fn get(
        &mut self,
        number: usize,
        load: impl FnOnce() -> io::Result<Vec<u8>>,
    ) -> io::Result<Rc<Vec<u8>>> {
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        if let Some((page, used)) = self.pages.get_mut(&number) {
            *used = clock;
            return Ok(Rc::clone(page));
        }
        let page = Rc::new(load()?);
        self.make_room(page.len());
        if page.len() <= self.budget {
            self.bytes = self.bytes.saturating_add(page.len());
            let _old = self.pages.insert(number, (Rc::clone(&page), clock));
        }
        Ok(page)
    }

    /// Lets the least recently used pages go until `more` bytes fit.
    fn make_room(&mut self, more: usize) {
        while self.bytes.saturating_add(more) > self.budget {
            let oldest = self
                .pages
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(number, _)| *number);
            let Some((page, _)) = oldest.and_then(|number| self.pages.remove(&number)) else {
                return;
            };
            self.bytes = self.bytes.saturating_sub(page.len());
        }
    }

    /// Bytes held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}
