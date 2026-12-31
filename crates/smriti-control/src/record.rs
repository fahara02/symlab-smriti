//! The records of the control log: every job opened, every progress checkpoint, every pause,
//! resume and cancel, every job's end. One line of text each, numbered from 1 without holes and
//! closed by a checksum, so a line torn by a power cut is seen and a person can read the log.

use smriti_core::{TimeMs, fnv1a};

use crate::class::Class;
use crate::job::{JobId, JobKind, Progress};
use crate::settings::{SettingKey, SettingValue, parse_value, value_text};

/// What a pause or a resume applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    /// Everything.
    All,
    /// Every ticket of a class.
    Class(Class),
    /// One job.
    Job(JobId),
}

/// One control decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlRecord {
    /// A job opened.
    Open {
        /// The job.
        job: JobId,
        /// What it does.
        kind: JobKind,
        /// Its class.
        class: Class,
        /// When.
        at: TimeMs,
        /// True for a job that ends only when the host closes it.
        open_ended: bool,
    },
    /// Where a job stood.
    Progress {
        /// The job.
        job: JobId,
        /// Its progress.
        progress: Progress,
    },
    /// A pause.
    Pause(Target),
    /// A resume.
    Resume(Target),
    /// Cancel asked of a job.
    Cancel(JobId),
    /// A job cancelled, nothing of it running.
    Cancelled(JobId),
    /// A job finished.
    Finished(JobId),
    /// A setting changed.
    Set {
        /// When.
        at: TimeMs,
        /// The setting.
        key: SettingKey,
        /// Its new value.
        value: SettingValue,
        /// Who asked.
        who: String,
        /// Why.
        why: String,
    },
}

/// A record with its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Numbered {
    /// Its number, from 1.
    pub seq: u64,
    /// The record.
    pub record: ControlRecord,
}

/// Why a line is not a record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RecordError {
    /// No checksum, or one that does not match.
    Checksum,
    /// A first word that names no record.
    Tag,
    /// A field that does not read.
    Field,
    /// Too few or too many fields.
    Count,
}

/// The text of a target.
fn target_text(target: Target) -> String {
    match target {
        Target::All => "all".to_owned(),
        Target::Class(class) => format!("class/{}", class.name()),
        Target::Job(job) => format!("job/{}", job.0),
    }
}

/// The target of a text.
fn target_of(text: &str) -> Result<Target, RecordError> {
    if text == "all" {
        return Ok(Target::All);
    }
    if let Some(name) = text.strip_prefix("class/") {
        return Class::from_name(name)
            .map(Target::Class)
            .ok_or(RecordError::Field);
    }
    let id = text.strip_prefix("job/").ok_or(RecordError::Field)?;
    number(id).map(|id| Target::Job(JobId(id)))
}

/// The body of a record: its words without number or checksum.
fn body(record: &ControlRecord) -> String {
    match record {
        ControlRecord::Open {
            job,
            kind,
            class,
            at,
            open_ended,
        } => format!(
            "open {} {} {} {} {}",
            job.0,
            kind.name(),
            class.name(),
            at.0,
            if *open_ended { "open-ended" } else { "counted" }
        ),
        ControlRecord::Progress { job, progress: p } => format!(
            "progress {} {} {} {} {} {} {}",
            job.0,
            p.done_items,
            p.failed_items,
            p.total_items,
            p.done_bytes,
            p.total_bytes,
            p.active_ms
        ),
        ControlRecord::Pause(target) => format!("pause {}", target_text(*target)),
        ControlRecord::Resume(target) => format!("resume {}", target_text(*target)),
        ControlRecord::Cancel(job) => format!("cancel {}", job.0),
        ControlRecord::Cancelled(job) => format!("cancelled {}", job.0),
        ControlRecord::Finished(job) => format!("finished {}", job.0),
        ControlRecord::Set {
            at,
            key,
            value,
            who,
            why,
        } => set_text(*at, *key, *value, (who, why)),
    }
}

/// The body of a setting change.
fn set_text(at: TimeMs, key: SettingKey, value: SettingValue, (who, why): (&str, &str)) -> String {
    let (value, who, why) = (value_text(value), escape(who), escape(why));
    format!("set {} {} {value} {who} {why}", at.0, key.name())
}

/// Free text as one word: `%`, space, `#` and line ends written as `%XX`.
fn escape(text: &str) -> String {
    let mut word = String::new();
    for character in text.chars() {
        match character {
            '%' | ' ' | '#' | '\n' | '\r' | '\t' => {
                word.push_str(&format!("%{:02X}", u32::from(character)));
            }
            other => word.push(other),
        }
    }
    if word.is_empty() {
        "%".to_owned()
    } else {
        word
    }
}

/// The free text of a word written by [`escape`].
fn unescape(word: &str) -> Result<String, RecordError> {
    if word == "%" {
        return Ok(String::new());
    }
    let mut text = String::new();
    let mut rest = word;
    while let Some(at) = rest.find('%') {
        text.push_str(rest.get(..at).ok_or(RecordError::Field)?);
        let code = rest
            .get(at.saturating_add(1)..at.saturating_add(3))
            .ok_or(RecordError::Field)?;
        let byte = u32::from_str_radix(code, 16).map_err(|_| RecordError::Field)?;
        text.push(char::from_u32(byte).ok_or(RecordError::Field)?);
        rest = rest.get(at.saturating_add(3)..).ok_or(RecordError::Field)?;
    }
    text.push_str(rest);
    Ok(text)
}

/// A setting change of its five fields.
fn set_of(fields: &[&str]) -> Result<ControlRecord, RecordError> {
    let [at, name, value, who, why] = fields else {
        return Err(RecordError::Count);
    };
    let key = SettingKey::from_name(name).ok_or(RecordError::Field)?;
    Ok(ControlRecord::Set {
        at: TimeMs(number(at)?),
        key,
        value: parse_value(key, value).map_err(|_| RecordError::Field)?,
        who: unescape(who)?,
        why: unescape(why)?,
    })
}

/// The line of a numbered record, with its newline.
#[must_use]
pub fn encode(numbered: &Numbered) -> String {
    let text = format!("{} {}", numbered.seq, body(&numbered.record));
    format!("{text} #{:016x}\n", fnv1a(text.as_bytes()))
}

/// The record of a line (without its newline).
///
/// # Errors
/// Why the line is not a record.
pub fn decode(line: &str) -> Result<Numbered, RecordError> {
    let (text, sum) = line.rsplit_once(" #").ok_or(RecordError::Checksum)?;
    let expected = format!("{:016x}", fnv1a(text.as_bytes()));
    if sum != expected {
        return Err(RecordError::Checksum);
    }
    let words: Vec<&str> = text.split(' ').collect();
    let Some((seq, rest)) = words.split_first() else {
        return Err(RecordError::Count);
    };
    let Some((tag, fields)) = rest.split_first() else {
        return Err(RecordError::Count);
    };
    let record = record_of(tag, fields)?;
    Ok(Numbered {
        seq: number(seq)?,
        record,
    })
}

/// A number field.
fn number(text: &str) -> Result<u64, RecordError> {
    text.parse::<u64>().map_err(|_| RecordError::Field)
}

/// The record of a tag and its fields.
fn record_of(tag: &str, fields: &[&str]) -> Result<ControlRecord, RecordError> {
    match (tag, fields) {
        ("open", [job, kind, class, at, ended]) => Ok(ControlRecord::Open {
            job: JobId(number(job)?),
            kind: JobKind::from_name(kind).ok_or(RecordError::Field)?,
            class: Class::from_name(class).ok_or(RecordError::Field)?,
            at: TimeMs(number(at)?),
            open_ended: ended_of(ended)?,
        }),
        ("progress", [job, rest @ ..]) => Ok(ControlRecord::Progress {
            job: JobId(number(job)?),
            progress: progress_of(rest)?,
        }),
        ("pause", [target]) => target_of(target).map(ControlRecord::Pause),
        ("resume", [target]) => target_of(target).map(ControlRecord::Resume),
        ("cancel", [job]) => Ok(ControlRecord::Cancel(JobId(number(job)?))),
        ("cancelled", [job]) => Ok(ControlRecord::Cancelled(JobId(number(job)?))),
        ("finished", [job]) => Ok(ControlRecord::Finished(JobId(number(job)?))),
        ("set", fields) => set_of(fields),
        ("open" | "pause" | "resume" | "cancel" | "cancelled" | "finished", _) => {
            Err(RecordError::Count)
        }
        _ => Err(RecordError::Tag),
    }
}

/// The end of a job: open-ended or counted.
fn ended_of(text: &str) -> Result<bool, RecordError> {
    match text {
        "open-ended" => Ok(true),
        "counted" => Ok(false),
        _ => Err(RecordError::Field),
    }
}

/// The progress of six fields.
fn progress_of(fields: &[&str]) -> Result<Progress, RecordError> {
    let [done, failed, total, done_bytes, total_bytes, active] = fields else {
        return Err(RecordError::Count);
    };
    Ok(Progress {
        done_items: number(done)?,
        failed_items: number(failed)?,
        total_items: number(total)?,
        done_bytes: number(done_bytes)?,
        total_bytes: number(total_bytes)?,
        active_ms: number(active)?,
    })
}

#[cfg(test)]
mod tests {
    use super::{ControlRecord, Numbered, RecordError, Target, decode, encode};
    use crate::class::Class;
    use crate::job::{JobId, JobKind, Progress};
    use smriti_core::TimeMs;

    // covers: REQ-CONTROL-009
    #[test]
    #[allow(clippy::too_many_lines)]
    fn every_record_reads_back_and_a_torn_line_is_seen() {
        let records = [
            ControlRecord::Open {
                job: JobId(3),
                kind: JobKind::FetchBack,
                class: Class::Person,
                at: TimeMs(17),
                open_ended: true,
            },
            ControlRecord::Progress {
                job: JobId(3),
                progress: Progress {
                    done_items: 1,
                    failed_items: 2,
                    total_items: 9,
                    done_bytes: 40,
                    total_bytes: 400,
                    active_ms: 5,
                },
            },
            ControlRecord::Pause(Target::Class(Class::Sync)),
            ControlRecord::Resume(Target::All),
            ControlRecord::Pause(Target::Job(JobId(3))),
            ControlRecord::Cancel(JobId(3)),
            ControlRecord::Cancelled(JobId(3)),
            ControlRecord::Finished(JobId(4)),
        ];
        let records = records.into_iter().chain([ControlRecord::Set {
            at: TimeMs(9),
            key: crate::settings::SettingKey::OffsetMinutes,
            value: crate::settings::SettingValue::Number(-60),
            who: "a person".to_owned(),
            why: "100% #right\nnow".to_owned(),
        }]);
        for (seq, record) in (1..).zip(records) {
            let numbered = Numbered { seq, record };
            let line = encode(&numbered);
            assert_eq!(decode(line.trim_end()), Ok(numbered));
            let torn = &line[..line.len() / 2];
            assert!(decode(torn).is_err());
        }
        assert_eq!(decode("1 open 2 #0"), Err(RecordError::Checksum));
    }
}
