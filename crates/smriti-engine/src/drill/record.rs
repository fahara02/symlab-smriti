//! The drill record as bytes: plain lines, one fact each, in a fixed order, then the signer's
//! public key and an ed25519 signature over every byte before the signature line. The same
//! record gives the same bytes on every machine. [`verify_drill`] needs nothing but the bytes
//! and the public key: it checks the signature, reads every line, and recomputes each place's
//! verdict from the results, so a record cannot claim more than its results show.

use ed25519_dalek::{Signature, Signer, Verifier};
use smriti_layout::ObjectId;
use smriti_store::{PlaceId, to_hex};

use super::key::{DrillKey, parse_hex32, verifying};
use super::{DrillFailure, DrillRecord, DrillResult, JournalHead, Outcome, PlaceVerdict};
use super::{RebuildMatch, RebuildReport, Selection, Verdict, verdicts};

/// The first line of every drill record.
pub const DRILL_RECORD_HEADER: &str = "smriti-drill-record 1";

/// Why a record does not verify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DrillVerifyError {
    /// It does not start with the header, or has no signature line.
    NotARecord,
    /// Signed by another key than the one given.
    WrongSigner,
    /// The signature does not match the bytes.
    BadSignature,
    /// A line could not be read; its number, from 1.
    Malformed(u32),
    /// A place's verdict differs from what its results show.
    VerdictsDisagree,
}

/// The record's bytes, signed with `key`.
pub fn sign_record(record: &DrillRecord, key: &DrillKey) -> Vec<u8> {
    let mut text = body_text(record);
    text.push_str(&format!("signer {}\n", to_hex(&key.public())));
    let signature = key.signing().sign(text.as_bytes());
    text.push_str(&format!("signature {}\n", to_hex(&signature.to_bytes())));
    text.into_bytes()
}

fn body_text(record: &DrillRecord) -> String {
    let mut text = format!("{DRILL_RECORD_HEADER}\n");
    text.push_str(&match &record.selection {
        Selection::Seeded { seed, count } => format!("selection seeded {seed} {count}\n"),
        Selection::Chosen(_objects) => "selection chosen\n".to_owned(),
    });
    text.push_str(&format!(
        "started {}\nfinished {}\n",
        record.started_ms, record.finished_ms
    ));
    text.push_str(&match record.journal_head {
        Some(head) => format!("journal {} {}\n", head.number, to_hex(&head.hash)),
        None => "journal none\n".to_owned(),
    });
    for object in &record.objects {
        text.push_str(&format!("object {}\n", to_hex(&object.0)));
    }
    for place in &record.places {
        text.push_str(&format!("place {place}\n"));
    }
    for result in &record.results {
        text.push_str(&format!(
            "result {} {} {} {} {}\n",
            to_hex(&result.object.0),
            result.place,
            outcome_word(result.outcome),
            result.bytes,
            result.elapsed_ms
        ));
    }
    text.push_str(&tail_text(record));
    text
}

/// The verdict lines and the rebuild line.
fn tail_text(record: &DrillRecord) -> String {
    let mut text = String::new();
    for verdict in &record.verdicts {
        text.push_str(&format!(
            "verdict {} {} {} {}\n",
            verdict.place,
            verdict_word(verdict.verdict),
            verdict.restored,
            verdict.failed
        ));
    }
    if let Some(rebuild) = &record.rebuild {
        text.push_str(&format!(
            "rebuild {} {} {} {} {} {}\n",
            rebuild.merge_ms,
            rebuild.index_ms,
            rebuild.verify_ms,
            rebuild.objects,
            rebuild.index_bytes,
            match_word(rebuild.matched)
        ));
    }
    text
}

fn match_word(matched: RebuildMatch) -> &'static str {
    match matched {
        RebuildMatch::Matched => "matched",
        RebuildMatch::Differs => "differs",
        RebuildMatch::NoLiveIndex => "no-live-index",
    }
}

fn parse_rebuild(fields: &[&str]) -> Option<RebuildReport> {
    let [merge, index, verify, objects, bytes, matched] = fields else {
        return None;
    };
    let matched = [
        RebuildMatch::Matched,
        RebuildMatch::Differs,
        RebuildMatch::NoLiveIndex,
    ]
    .into_iter()
    .find(|candidate| match_word(*candidate) == *matched)?;
    Some(RebuildReport {
        merge_ms: merge.parse().ok()?,
        index_ms: index.parse().ok()?,
        verify_ms: verify.parse().ok()?,
        objects: objects.parse().ok()?,
        index_bytes: bytes.parse().ok()?,
        matched,
    })
}

fn outcome_word(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Restored => "restored",
        Outcome::Missing => "missing",
        Outcome::Damaged => "damaged",
        Outcome::Failed(DrillFailure::Unreachable) => "failed-unreachable",
        Outcome::Failed(DrillFailure::Refused) => "failed-refused",
        Outcome::Failed(DrillFailure::Sealing) => "failed-sealing",
        Outcome::Failed(DrillFailure::Io) => "failed-io",
        Outcome::Failed(DrillFailure::Scratch) => "failed-scratch",
    }
}

fn outcome_of(word: &str) -> Option<Outcome> {
    [
        Outcome::Restored,
        Outcome::Missing,
        Outcome::Damaged,
        Outcome::Failed(DrillFailure::Unreachable),
        Outcome::Failed(DrillFailure::Refused),
        Outcome::Failed(DrillFailure::Sealing),
        Outcome::Failed(DrillFailure::Io),
        Outcome::Failed(DrillFailure::Scratch),
    ]
    .into_iter()
    .find(|outcome| outcome_word(*outcome) == word)
}

fn verdict_word(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::ProvedRestorable => "proved-restorable",
        Verdict::NotProved => "not-proved",
        Verdict::NothingTried => "nothing-tried",
    }
}

fn verdict_of(word: &str) -> Option<Verdict> {
    [
        Verdict::ProvedRestorable,
        Verdict::NotProved,
        Verdict::NothingTried,
    ]
    .into_iter()
    .find(|verdict| verdict_word(*verdict) == word)
}

/// Checks `bytes` against `public` and reads the record.
pub fn verify_drill(bytes: &[u8], public: &[u8; 32]) -> Result<DrillRecord, DrillVerifyError> {
    let text = std::str::from_utf8(bytes).map_err(|_bad| DrillVerifyError::NotARecord)?;
    let body_end = text
        .trim_end_matches('\n')
        .rfind('\n')
        .map(|at| at.saturating_add(1))
        .ok_or(DrillVerifyError::NotARecord)?;
    let (signed, signature_line) = text.split_at(body_end);
    let signature = signature_line
        .trim_end()
        .strip_prefix("signature ")
        .and_then(parse_hex64)
        .ok_or(DrillVerifyError::NotARecord)?;
    let signer_line = format!("signer {}\n", to_hex(public));
    if !signed.ends_with(&signer_line) {
        return Err(DrillVerifyError::WrongSigner);
    }
    let key = verifying(public).ok_or(DrillVerifyError::WrongSigner)?;
    key.verify(signed.as_bytes(), &Signature::from_bytes(&signature))
        .map_err(|_bad| DrillVerifyError::BadSignature)?;
    let body = signed.strip_suffix(&signer_line).unwrap_or(signed);
    let record = parse_body(body)?;
    let expected = verdicts(&record.places, record.objects.len(), &record.results);
    if expected != record.verdicts {
        return Err(DrillVerifyError::VerdictsDisagree);
    }
    Ok(record)
}

fn parse_hex64(text: &str) -> Option<[u8; 64]> {
    let digits = text.as_bytes();
    if digits.len() != 128 {
        return None;
    }
    let mut bytes = [0_u8; 64];
    for (slot, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *slot = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(bytes)
}

fn empty_record() -> DrillRecord {
    DrillRecord {
        selection: Selection::Chosen(Vec::new()),
        started_ms: 0,
        finished_ms: 0,
        journal_head: None,
        objects: Vec::new(),
        places: Vec::new(),
        results: Vec::new(),
        verdicts: Vec::new(),
        rebuild: None,
    }
}

fn parse_body(body: &str) -> Result<DrillRecord, DrillVerifyError> {
    let mut lines = body.lines();
    if lines.next() != Some(DRILL_RECORD_HEADER) {
        return Err(DrillVerifyError::NotARecord);
    }
    let mut record = empty_record();
    for (index, line) in lines.enumerate() {
        let number = u32::try_from(index.saturating_add(2)).unwrap_or(u32::MAX);
        parse_line(&mut record, line).ok_or(DrillVerifyError::Malformed(number))?;
    }
    if let Selection::Chosen(objects) = &mut record.selection {
        objects.clone_from(&record.objects);
    }
    Ok(record)
}

fn parse_line(record: &mut DrillRecord, line: &str) -> Option<()> {
    let (word, rest) = line.split_once(' ')?;
    let fields: Vec<&str> = rest.split(' ').collect();
    match word {
        "selection" => record.selection = parse_selection(&fields)?,
        "started" => record.started_ms = rest.parse().ok()?,
        "finished" => record.finished_ms = rest.parse().ok()?,
        "journal" => record.journal_head = parse_journal(&fields)?,
        "object" => record.objects.push(ObjectId(parse_hex32(rest)?)),
        "place" => record.places.push(PlaceId::from_hex(rest)?),
        "result" => record.results.push(parse_result(&fields)?),
        "verdict" => record.verdicts.push(parse_verdict(&fields)?),
        "rebuild" => record.rebuild = Some(parse_rebuild(&fields)?),
        _unknown => return None,
    }
    Some(())
}

fn parse_selection(fields: &[&str]) -> Option<Selection> {
    match fields {
        ["seeded", seed, count] => Some(Selection::Seeded {
            seed: seed.parse().ok()?,
            count: count.parse().ok()?,
        }),
        ["chosen"] => Some(Selection::Chosen(Vec::new())),
        _other => None,
    }
}

fn parse_journal(fields: &[&str]) -> Option<Option<JournalHead>> {
    match fields {
        ["none"] => Some(None),
        [number, hash] => Some(Some(JournalHead {
            number: number.parse().ok()?,
            hash: parse_hex32(hash)?,
        })),
        _other => None,
    }
}

fn parse_result(fields: &[&str]) -> Option<DrillResult> {
    let [object, place, outcome, bytes, elapsed] = fields else {
        return None;
    };
    Some(DrillResult {
        object: ObjectId(parse_hex32(object)?),
        place: PlaceId::from_hex(place)?,
        outcome: outcome_of(outcome)?,
        bytes: bytes.parse().ok()?,
        elapsed_ms: elapsed.parse().ok()?,
    })
}

fn parse_verdict(fields: &[&str]) -> Option<PlaceVerdict> {
    let [place, verdict, restored, failed] = fields else {
        return None;
    };
    Some(PlaceVerdict {
        place: PlaceId::from_hex(place)?,
        verdict: verdict_of(verdict)?,
        restored: restored.parse().ok()?,
        failed: failed.parse().ok()?,
    })
}
