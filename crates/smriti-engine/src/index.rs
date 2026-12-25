//! The index: the engine's cache of every object and copy, folded from the facts the core
//! commits (or replays at opening) with the core's own fold, answering the core's scans and
//! fetches. Its memory is bounded whatever the archive's size (guarantee 10):
//!
//! - new and changed records wait in a sorted table in memory, up to a byte budget;
//! - when it is full, it is merged with the sorted run on disk into a new run, streamed page by
//!   page, and the old run is deleted (one level: the simplest sound design, since records are
//!   never deleted and every merge is a sequential pass);
//! - lookups go through the first id of every page, kept in memory, and a cache of pages with
//!   a fixed byte budget; scans and the canonical bytes stream through both in id order.
//!
//! Each record is kept in its canonical encoding. The canonical bytes of the whole index (the
//! place table, then every record in id order) are the same however the records lie in pages,
//! so a live index and a rebuilt one compare byte for byte (guarantee 6). The run is a cache
//! made in this run of the engine: every page carries its SHA-256, a torn or changed page is
//! found when read and reported (as `DecodeError::Truncated`), never trusted, and the folder
//! is emptied when the index is made again at the next opening.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::btree_map::Range;
use std::fs::{self, File};
use std::io::{self, Write};
use std::iter::Peekable;
use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use smriti_core::{
    Decode, DecodeError, Decoder, DomainLevel, DurationMs, Encode, Encoder, EventKind, Fact,
    ObjectId, ObjectRecord, PlaceId, PlaceTable, RepairRank, ScanOrder, Step, TimeMs, WishAnswer,
    wants_check_scan, wants_repair_scan,
};

use crate::pages::{self, PageCache, PageRef, RunWriter};

/// What a scan judges by: the counting level, the copies target and the check lead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanRule {
    /// The level copies are counted at.
    pub level: DomainLevel,
    /// The copies target.
    pub target: u64,
    /// How long before its age runs out a copy is due for a check.
    pub lead: DurationMs,
}

/// One scan as the core asked it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanRequest<'a> {
    /// The order.
    pub order: ScanOrder,
    /// Only objects after this one (check order).
    pub after: Option<ObjectId>,
    /// The most objects to give.
    pub limit: u32,
    /// The moment to judge by.
    pub as_of: TimeMs,
    /// The attached places.
    pub at_places: &'a [PlaceId],
}

/// The budgets of an index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexLimits {
    /// Bytes of records waiting in memory before they are merged into the run. Default 8 MiB.
    pub memtable_bytes: usize,
    /// Bytes of pages the cache holds. Default 16 MiB.
    pub cache_bytes: usize,
    /// Bytes of one page, about. Default 64 KiB.
    pub page_bytes: usize,
}

impl Default for IndexLimits {
    fn default() -> Self {
        IndexLimits {
            memtable_bytes: 8_388_608,
            cache_bytes: 16_777_216,
            page_bytes: 65_536,
        }
    }
}

/// The sorted run on disk.
#[derive(Debug)]
struct Run {
    path: PathBuf,
    file: File,
    pages: Vec<PageRef>,
    cache: RefCell<PageCache>,
}

/// Folders of indexes made in the system's temporary folder, numbered within the process.
static NEXT_FOLDER: AtomicU64 = AtomicU64::new(0);

/// Every object's record, encoded, and the place table.
#[derive(Debug)]
pub struct Index {
    places: PlaceTable,
    memtable: BTreeMap<ObjectId, Box<[u8]>>,
    memtable_bytes: usize,
    run: Option<Run>,
    count: usize,
    folder: Option<PathBuf>,
    made: Option<PathBuf>,
    generation: u64,
    limits: IndexLimits,
}

impl Index {
    /// An empty index whose run lies in `folder` (emptied when first used), or in a new folder
    /// in the system's temporary folder; with `limits`.
    pub fn new(folder: Option<PathBuf>, limits: IndexLimits) -> Index {
        Index {
            places: PlaceTable::default(),
            memtable: BTreeMap::new(),
            memtable_bytes: 0,
            run: None,
            count: 0,
            folder,
            made: None,
            generation: 0,
            limits,
        }
    }

    /// Folds one committed fact.
    pub fn apply(&mut self, fact: &Fact) -> Result<(), DecodeError> {
        self.places.apply(fact);
        if let Some(record) = ObjectRecord::from_accepted(fact) {
            if self.stored(record.object)?.is_none() {
                self.count = self.count.saturating_add(1);
                self.put(record.object, encode_record(&record));
            }
        } else if let Some(object) = fact.object() {
            if let Some(stored) = self.stored(object)? {
                let mut record = decode_record(&stored)?;
                record.apply(fact);
                self.put(object, encode_record(&record));
            }
        }
        if self.memtable_bytes > self.limits.memtable_bytes {
            self.merge().map_err(|_io| DecodeError::Truncated)?;
        }
        Ok(())
    }

    /// Folds the facts of a step's `Committed` and `Replayed` events.
    pub fn take_step(&mut self, step: &Step) -> Result<(), DecodeError> {
        for event in &step.events {
            if let EventKind::Committed { facts, .. } | EventKind::Replayed { facts, .. } =
                &event.kind
            {
                for fact in facts {
                    self.apply(fact)?;
                }
            }
        }
        Ok(())
    }

    /// The record of `object`, if the index has one.
    pub fn record(&self, object: ObjectId) -> Result<Option<ObjectRecord>, DecodeError> {
        self.stored(object)?
            .map(|stored| decode_record(&stored))
            .transpose()
    }

    /// The place table folded from the facts.
    pub fn places(&self) -> &PlaceTable {
        &self.places
    }

    /// The number of objects.
    pub fn len(&self) -> usize {
        self.count
    }

    /// True when the index has no object.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Every object's record, in id order, streamed and decoded one at a time; a damaged page
    /// gives an error.
    pub fn records(&self) -> impl Iterator<Item = Result<ObjectRecord, DecodeError>> + '_ {
        self.entries(None)
            .map(|entry| entry.and_then(|(_, stored)| decode_record(&stored)))
    }

    /// The ids of every object, in order, streamed; the walk ends early at a damaged page.
    pub fn objects(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.entries(None)
            .map_while(|entry| entry.ok().map(|(id, _)| id))
    }

    /// Bytes of pages the cache holds now.
    pub fn cached_bytes(&self) -> usize {
        self.run
            .as_ref()
            .map_or(0, |run| run.cache.borrow().bytes())
    }

    /// The folder the run lies in, once one was written.
    pub fn folder(&self) -> Option<&Path> {
        self.run.as_ref().and_then(|run| run.path.parent())
    }

    /// Writes the canonical bytes: the place table, then every record in id order.
    pub fn write_to(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut head = Encoder::new();
        self.places.encode(&mut head);
        head.u64(u64::try_from(self.count).unwrap_or(u64::MAX));
        out.write_all(head.bytes())?;
        for entry in self.entries(None) {
            let (_, record) = entry.map_err(|_damaged| io::Error::other("damaged index page"))?;
            out.write_all(&record)?;
        }
        Ok(())
    }

    /// The canonical bytes, in memory.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // Writing into a vector fails only at a damaged page; the bytes so far are given.
        let _written = self.write_to(&mut out);
        out
    }

    /// Writes the canonical bytes to the file at `path`, replacing it whole.
    pub fn write_file(&self, path: &Path) -> Result<(), crate::error::EngineError> {
        crate::home::replace_file(path, &mut |out| self.write_to(out))
    }

    /// Answers a scan with the core's own functions, streaming the records.
    pub fn scan(
        &self,
        rule: ScanRule,
        request: &ScanRequest<'_>,
    ) -> Result<WishAnswer, DecodeError> {
        match request.order {
            ScanOrder::Repair => self.repair_scan(rule, request),
            ScanOrder::Check => self.check_scan(rule, request),
        }
    }

    /// Objects below their target that a write among the attached places would help, fewest
    /// valid copies first, then the oldest check. At most `limit` are held while streaming.
    fn repair_scan(
        &self,
        rule: ScanRule,
        request: &ScanRequest<'_>,
    ) -> Result<WishAnswer, DecodeError> {
        let limit = usize::try_from(request.limit).unwrap_or(usize::MAX);
        let mut ranked: Vec<(RepairRank, ObjectId)> = Vec::new();
        let mut more = false;
        for entry in self.entries(None) {
            let (object, stored) = entry?;
            let record = decode_record(&stored)?;
            let judged = (rule.level, rule.target, request.as_of);
            let Some(rank) = wants_repair_scan(&record, &self.places, judged, request.at_places)
            else {
                continue;
            };
            ranked.push((rank, object));
            ranked.sort_unstable();
            if ranked.len() > limit {
                let _last = ranked.pop();
                more = true;
            }
        }
        let objects = ranked.into_iter().map(|(_, id)| id).collect();
        Ok(WishAnswer::Scanned {
            objects,
            end: !more,
        })
    }

    /// Objects after the cursor with a copy due for a check, or an approved removal waiting.
    fn check_scan(
        &self,
        rule: ScanRule,
        request: &ScanRequest<'_>,
    ) -> Result<WishAnswer, DecodeError> {
        let limit = usize::try_from(request.limit).unwrap_or(usize::MAX);
        let mut wanted: Vec<ObjectId> = Vec::new();
        for entry in self.entries(request.after) {
            if wanted.len() > limit {
                break;
            }
            let (object, stored) = entry?;
            let record = decode_record(&stored)?;
            let judged = (request.as_of, rule.lead);
            if wants_check_scan(&record, &self.places, judged, request.at_places) {
                wanted.push(object);
            }
        }
        let end = wanted.len() <= limit;
        wanted.truncate(limit);
        Ok(WishAnswer::Scanned {
            objects: wanted,
            end,
        })
    }

    /// The stored bytes of `object`: the table in memory first, then the run.
    fn stored(&self, object: ObjectId) -> Result<Option<Vec<u8>>, DecodeError> {
        if let Some(stored) = self.memtable.get(&object) {
            return Ok(Some(stored.to_vec()));
        }
        let Some(run) = &self.run else {
            return Ok(None);
        };
        let position = run.pages.partition_point(|page| page.first <= object);
        let Some(number) = position.checked_sub(1) else {
            return Ok(None);
        };
        let Some(page) = run.pages.get(number) else {
            return Ok(None);
        };
        let payload = run
            .cache
            .borrow_mut()
            .get(number, || pages::read_page(&run.file, page))
            .map_err(|_damaged| DecodeError::Truncated)?;
        pages::find_in(&payload, object).map_err(|_damaged| DecodeError::Truncated)
    }

    /// Puts a record in the table in memory.
    fn put(&mut self, object: ObjectId, stored: Box<[u8]>) {
        let added = stored.len().saturating_add(ENTRY_OVERHEAD_BYTES);
        self.memtable_bytes = self.memtable_bytes.saturating_add(added);
        if let Some(old) = self.memtable.insert(object, stored) {
            let removed = old.len().saturating_add(ENTRY_OVERHEAD_BYTES);
            self.memtable_bytes = self.memtable_bytes.saturating_sub(removed);
        }
    }

    /// Every record in id order after `after`: the table in memory over the run.
    fn entries(&self, after: Option<ObjectId>) -> Merged<'_> {
        let start = after.map_or(Bound::Unbounded, Bound::Excluded);
        Merged {
            memory: self.memtable.range((start, Bound::Unbounded)).peekable(),
            disk: self.run.as_ref().map(|run| RunCursor::new(run, after)),
            disk_next: None,
        }
    }

    /// Merges the table in memory into a new run, streamed, and drops the old run.
    fn merge(&mut self) -> io::Result<()> {
        let folder = self.ensure_folder()?;
        self.generation = self.generation.saturating_add(1);
        let path = folder.join(format!("run-{:08}.pages", self.generation));
        let mut writer = RunWriter::create(&path, self.limits.page_bytes)?;
        for entry in self.entries(None) {
            let (object, stored) = entry.map_err(|_damaged| io::Error::other("damaged page"))?;
            writer.push(object, &stored)?;
        }
        let pages = writer.finish()?;
        let file = File::open(&path)?;
        let cache = RefCell::new(PageCache::new(self.limits.cache_bytes));
        let old = self.run.replace(Run {
            path,
            file,
            pages,
            cache,
        });
        if let Some(old) = old {
            let _gone = fs::remove_file(old.path);
        }
        self.memtable.clear();
        self.memtable_bytes = 0;
        Ok(())
    }

    /// The folder of the run, made (or emptied) on first use.
    fn ensure_folder(&mut self) -> io::Result<PathBuf> {
        if let Some(made) = &self.made {
            return Ok(made.clone());
        }
        let folder = self.folder.clone().unwrap_or_else(|| {
            let number = NEXT_FOLDER.fetch_add(1, Ordering::Relaxed);
            let name = format!("smriti-index-{}-{number}", std::process::id());
            std::env::temp_dir().join(name)
        });
        if folder.exists() {
            fs::remove_dir_all(&folder)?;
        }
        fs::create_dir_all(&folder)?;
        self.made = Some(folder.clone());
        Ok(folder)
    }
}

impl Default for Index {
    fn default() -> Self {
        Index::new(None, IndexLimits::default())
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        if let Some(made) = self.made.take() {
            self.run = None;
            // A cache: what cannot be removed now is emptied when the folder is used again.
            let _gone = fs::remove_dir_all(made);
        }
    }
}

/// Bytes counted for each entry of the table in memory besides its record: its id, the box
/// and the tree's share.
const ENTRY_OVERHEAD_BYTES: usize = 80;

/// A walk through the run's pages in order, one page in memory at a time, read directly
/// (not through the cache, so a scan does not push out the pages lookups use).
struct RunCursor<'a> {
    run: &'a Run,
    page: usize,
    payload: Vec<u8>,
    at: usize,
    after: Option<ObjectId>,
}

impl<'a> RunCursor<'a> {
    fn new(run: &'a Run, after: Option<ObjectId>) -> RunCursor<'a> {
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
    fn next_entry(&mut self) -> Option<Result<(ObjectId, Vec<u8>), DecodeError>> {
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
struct Merged<'a> {
    memory: Peekable<Range<'a, ObjectId, Box<[u8]>>>,
    disk: Option<RunCursor<'a>>,
    disk_next: Option<(ObjectId, Vec<u8>)>,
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

/// A record's canonical bytes, without the encoding's version.
fn encode_record(record: &ObjectRecord) -> Box<[u8]> {
    let version_bytes = Encoder::new().bytes().len();
    let mut out = Encoder::new();
    record.encode(&mut out);
    out.bytes().get(version_bytes..).unwrap_or_default().into()
}

/// Reads a record's canonical bytes back, refusing anything else.
fn decode_record(bytes: &[u8]) -> Result<ObjectRecord, DecodeError> {
    let mut input = Decoder::new(bytes);
    let record = ObjectRecord::decode(&mut input)?;
    input.finish()?;
    Ok(record)
}
