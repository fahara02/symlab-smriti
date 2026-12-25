//! The index: the edge's cache of every object and copy, folded from committed facts with the
//! core's own fold. It answers the core's scans and fetches. A real edge keeps it on disk; here
//! it is a map, outside the core's budgets.

use std::collections::BTreeMap;

use smriti_core::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Index {
    pub places: PlaceTable,
    pub objects: BTreeMap<ObjectId, ObjectRecord>,
    /// Labels by object, folded from `Labelled` facts.
    pub labels: BTreeMap<ObjectId, Vec<Label>>,
}

impl Index {
    pub fn apply(&mut self, fact: &Fact) {
        self.places.apply(fact);
        if let Fact::Labelled(change) = fact {
            let labels = self.labels.entry(change.object).or_default();
            if let Ok(next) = changed_labels(labels, change) {
                *labels = next;
            }
        }
        if let Some(record) = ObjectRecord::from_accepted(fact) {
            self.objects.entry(record.object).or_insert(record);
            return;
        }
        for object in [fact.object(), fact.also_about()].into_iter().flatten() {
            if let Some(record) = self.objects.get_mut(&object) {
                record.apply(fact);
            }
        }
    }

    /// Folds the facts of the step's `Committed` and `Replayed` events.
    pub fn take_step(&mut self, step: &Step) {
        for event in &step.events {
            match &event.kind {
                EventKind::Committed { facts, .. } | EventKind::Replayed { facts, .. } => {
                    for fact in facts {
                        self.apply(fact);
                    }
                }
                _ => {}
            }
        }
    }

    /// The canonical bytes, to compare a live index with one rebuilt from files.
    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Encoder::new();
        self.places.encode(&mut out);
        let records: Vec<ObjectRecord> = self.objects.values().cloned().collect();
        out.list(&records);
        for (object, labels) in &self.labels {
            object.encode(&mut out);
            out.list(labels);
        }
        out.into_bytes()
    }

    /// Answers a scan with the core's own functions.
    pub fn scan(
        &self,
        settings: &SettingsDraft,
        (order, after, limit, as_of): (ScanOrder, Option<ObjectId>, u32, TimeMs),
        at_places: &[PlaceId],
    ) -> WishAnswer {
        let limit = limit as usize;
        match order {
            ScanOrder::Repair => {
                let mut ranked: Vec<(RepairRank, ObjectId)> = self
                    .objects
                    .values()
                    .filter_map(|record| {
                        let rule = (settings.count_level, settings.copies_target, as_of);
                        wants_repair_scan(record, &self.places, rule, at_places)
                            .map(|rank| (rank, record.object))
                    })
                    .collect();
                ranked.sort();
                let end = ranked.len() <= limit;
                let objects = ranked.into_iter().take(limit).map(|(_, id)| id).collect();
                WishAnswer::Scanned { objects, end }
            }
            ScanOrder::Place { place, requested } => {
                let wanted: Vec<ObjectId> = self
                    .objects
                    .range((
                        after.map_or(std::ops::Bound::Unbounded, std::ops::Bound::Excluded),
                        std::ops::Bound::Unbounded,
                    ))
                    .filter(|(_, record)| place_check_due(record, place, requested))
                    .map(|(id, _)| *id)
                    .take(limit + 1)
                    .collect();
                let end = wanted.len() <= limit;
                let objects = wanted.into_iter().take(limit).collect();
                WishAnswer::Scanned { objects, end }
            }
            ScanOrder::Check => {
                let lead = DurationMs(settings.check_lead_ms);
                let wanted: Vec<ObjectId> = self
                    .objects
                    .range((
                        after.map_or(std::ops::Bound::Unbounded, std::ops::Bound::Excluded),
                        std::ops::Bound::Unbounded,
                    ))
                    .filter(|(_, record)| {
                        wants_check_scan(record, &self.places, (as_of, lead), at_places)
                    })
                    .map(|(id, _)| *id)
                    .take(limit + 1)
                    .collect();
                let end = wanted.len() <= limit;
                let objects = wanted.into_iter().take(limit).collect();
                WishAnswer::Scanned { objects, end }
            }
        }
    }
}
