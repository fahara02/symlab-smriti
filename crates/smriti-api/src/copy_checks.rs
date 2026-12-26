//! A fetch that could not read a copy, or found it not hashing to its name, has that one copy
//! checked by the archive (`Engine::request_copy_check`): only that copy, and only once the
//! job's files are delivered and the job is final, so the person is not held up and no other
//! copy at the place is checked. Each copy is asked once per job; whether it was asked, or why
//! not, is in the job's record (`checks`) and in the event `job.checks_asked`.

use serde_json::json;
use smriti_core::{ObjectId, PlaceId};

use crate::ids::{object_text, place_text};
use crate::jobs::CopyCheck;
use crate::worker::Worker;

impl Worker {
    /// Notes the copies of `object` a fetch found in doubt, once each.
    pub(crate) fn note_doubts(&mut self, object: ObjectId, places: Vec<PlaceId>) {
        for place in places {
            if !self.copy_doubts.contains(&(object, place)) {
                self.copy_doubts.push((object, place));
            }
        }
    }

    /// Asks the archive to check each copy job `number` found in doubt, and records the
    /// outcome in the job.
    pub(crate) fn ask_copy_checks(&mut self, number: u64) {
        let doubts = std::mem::take(&mut self.copy_doubts);
        if doubts.is_empty() {
            return;
        }
        let mut checks = Vec::with_capacity(doubts.len());
        for (object, place) in doubts {
            let asked = self.with_engine(|engine| engine.request_copy_check(place, object));
            checks.push(CopyCheck {
                object: object_text(object),
                place: place_text(place),
                asked: asked.is_ok(),
                refused: asked.err().and_then(|error| {
                    let body = error.body();
                    let code = body.get("error").and_then(|inner| inner.get("code"));
                    code.and_then(serde_json::Value::as_str).map(str::to_owned)
                }),
            });
        }
        let mut jobs = self.shared.jobs();
        if let Some(job) = jobs.get_mut(number) {
            job.checks.clone_from(&checks);
        }
        let _saved = jobs.save();
        drop(jobs);
        let data = json!({ "job": number, "checks": checks });
        let _seq = self.emit("job.checks_asked", data, None);
    }
}
