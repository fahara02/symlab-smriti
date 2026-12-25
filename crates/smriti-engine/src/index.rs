//! The index: the engine's cache of every object and copy, folded from the facts the core
//! commits (or replays at opening) with the core's own fold. It answers the core's scans and
//! fetches. Each record is kept in its canonical encoding, which is about a third of its size
//! in memory; the index file is the place table and every record, in the canonical encoding of
//! the core's tests, so a live index and a rebuilt one compare byte for byte.

use std::collections::BTreeMap;
use std::io::{self, Write};
use std::ops::Bound;

use smriti_core::{
    Decode, DecodeError, Decoder, DomainLevel, DurationMs, Encode, Encoder, EventKind, Fact, Label,
    ObjectId, ObjectRecord, PlaceId, PlaceTable, RepairRank, ScanOrder, Step, TimeMs, WishAnswer,
    changed_labels, wants_check_scan, wants_repair_scan,
};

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

/// Every object's record, encoded, the place table, and every object's labels.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    places: PlaceTable,
    objects: BTreeMap<ObjectId, Box<[u8]>>,
    labels: BTreeMap<ObjectId, Vec<Label>>,
}

impl Index {
    /// Folds one committed fact.
    pub fn apply(&mut self, fact: &Fact) -> Result<(), DecodeError> {
        self.places.apply(fact);
        if let Fact::Labelled(change) = fact {
            self.relabel(change);
            return Ok(());
        }
        if let Some(record) = ObjectRecord::from_accepted(fact) {
            let _kept = self
                .objects
                .entry(record.object)
                .or_insert_with(|| encode_record(&record));
            return Ok(());
        }
        let Some(stored) = fact
            .object()
            .and_then(|object| self.objects.get_mut(&object))
        else {
            return Ok(());
        };
        let mut record = decode_record(stored)?;
        record.apply(fact);
        *stored = encode_record(&record);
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
        self.objects
            .get(&object)
            .map(|stored| decode_record(stored))
            .transpose()
    }

    /// Applies a change of labels, unless the fold skips it (see `changed_labels`).
    fn relabel(&mut self, change: &smriti_core::LabelChange) {
        let Ok(next) = changed_labels(self.labels(change.object), change) else {
            return;
        };
        if next.is_empty() {
            let _gone = self.labels.remove(&change.object);
        } else {
            let _earlier = self.labels.insert(change.object, next);
        }
    }

    /// The labels of `object`, sorted by key; none when it has none. Labels set for an object
    /// not accepted (yet) are kept too: the fold does not depend on the order of the facts.
    pub fn labels(&self, object: ObjectId) -> &[Label] {
        self.labels.get(&object).map_or(&[], Vec::as_slice)
    }

    /// The place table folded from the facts.
    pub fn places(&self) -> &PlaceTable {
        &self.places
    }

    /// The number of objects.
    pub fn len(&self) -> usize {
        self.objects.len()
    }

    /// True when the index has no object.
    pub fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// Every object's record, in id order, decoded one at a time.
    pub fn records(&self) -> impl Iterator<Item = Result<ObjectRecord, DecodeError>> + '_ {
        self.objects.values().map(|stored| decode_record(stored))
    }

    /// The ids of every object, in order.
    pub fn objects(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.objects.keys().copied()
    }

    /// Writes the canonical bytes: the place table, then every record in id order.
    pub fn write_to(&self, out: &mut dyn Write) -> io::Result<()> {
        let mut head = Encoder::new();
        self.places.encode(&mut head);
        head.u64(u64::try_from(self.objects.len()).unwrap_or(u64::MAX));
        out.write_all(head.bytes())?;
        for stored in self.objects.values() {
            out.write_all(stored)?;
        }
        let mut tail = Encoder::new();
        tail.u64(u64::try_from(self.labels.len()).unwrap_or(u64::MAX));
        for (object, labels) in &self.labels {
            object.encode(&mut tail);
            tail.list(labels);
        }
        let version_bytes = Encoder::new().bytes().len();
        out.write_all(tail.bytes().get(version_bytes..).unwrap_or_default())?;
        Ok(())
    }

    /// The canonical bytes, in memory.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        // Writing into a vector cannot fail.
        let _written = self.write_to(&mut out);
        out
    }

    /// Answers a scan with the core's own functions.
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
    /// valid copies first, then the oldest check.
    fn repair_scan(
        &self,
        rule: ScanRule,
        request: &ScanRequest<'_>,
    ) -> Result<WishAnswer, DecodeError> {
        let mut ranked: Vec<(RepairRank, ObjectId)> = Vec::new();
        for stored in self.objects.values() {
            let record = decode_record(stored)?;
            let judged = (rule.level, rule.target, request.as_of);
            if let Some(rank) = wants_repair_scan(&record, &self.places, judged, request.at_places)
            {
                ranked.push((rank, record.object));
            }
        }
        ranked.sort_unstable();
        let limit = usize::try_from(request.limit).unwrap_or(usize::MAX);
        let end = ranked.len() <= limit;
        let objects = ranked.into_iter().take(limit).map(|(_, id)| id).collect();
        Ok(WishAnswer::Scanned { objects, end })
    }

    /// Objects after the cursor with a copy due for a check, or an approved removal waiting.
    fn check_scan(
        &self,
        rule: ScanRule,
        request: &ScanRequest<'_>,
    ) -> Result<WishAnswer, DecodeError> {
        let limit = usize::try_from(request.limit).unwrap_or(usize::MAX);
        let start = request.after.map_or(Bound::Unbounded, Bound::Excluded);
        let mut wanted: Vec<ObjectId> = Vec::new();
        for (id, stored) in self.objects.range((start, Bound::Unbounded)) {
            if wanted.len() > limit {
                break;
            }
            let record = decode_record(stored)?;
            let judged = (request.as_of, rule.lead);
            if wants_check_scan(&record, &self.places, judged, request.at_places) {
                wanted.push(*id);
            }
        }
        let end = wanted.len() <= limit;
        wanted.truncate(limit);
        Ok(WishAnswer::Scanned {
            objects: wanted,
            end,
        })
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

impl Index {
    /// Writes the canonical bytes to the file at `path`, replacing it whole.
    pub fn write_file(&self, path: &std::path::Path) -> Result<(), crate::error::EngineError> {
        crate::home::replace_file(path, &mut |out| self.write_to(out))
    }
}
