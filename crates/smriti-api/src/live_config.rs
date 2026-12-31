//! Configuration read and changed live: the archive's settings with the engine's own defaults
//! and ranges, checked as a whole, written to the daemon's configuration journal before they
//! take effect, and applied by opening the archive again from its files.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::defaults::{self, Bound};
use smriti_core::{DomainLevel, Settings, SettingsDraft, SettingsProblem};
use smriti_engine::EngineConfig;

use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::lines_file::LinesFile;
use crate::reads::parse;
use crate::worker::{Meta, Worker};

/// One numeric setting: its bound, and how to read and write it in a draft.
struct Setting {
    bound: Bound,
    get: fn(&SettingsDraft) -> u64,
    set: fn(&mut SettingsDraft, u64),
}

/// The archive's numeric settings, every one live (applied when the archive reopens).
const SETTINGS: &[Setting] = &[
    Setting {
        bound: defaults::COPIES_TARGET,
        get: |d| d.copies_target,
        set: |d, v| d.copies_target = v,
    },
    Setting {
        bound: defaults::REMOVAL_DEVICES_MIN,
        get: |d| d.removal_devices_min,
        set: |d, v| d.removal_devices_min = v,
    },
    Setting {
        bound: defaults::REMOVAL_OTHER_SITES_MIN,
        get: |d| d.removal_other_sites_min,
        set: |d, v| d.removal_other_sites_min = v,
    },
    Setting {
        bound: defaults::HOLD_MS,
        get: |d| d.hold_ms,
        set: |d, v| d.hold_ms = v,
    },
    Setting {
        bound: defaults::HOLD_MARGIN_MS,
        get: |d| d.hold_margin_ms,
        set: |d, v| d.hold_margin_ms = v,
    },
    Setting {
        bound: defaults::WISH_DEADLINE_MS,
        get: |d| d.wish_deadline_ms,
        set: |d, v| d.wish_deadline_ms = v,
    },
    Setting {
        bound: defaults::CHECK_LEAD_MS,
        get: |d| d.check_lead_ms,
        set: |d, v| d.check_lead_ms = v,
    },
    Setting {
        bound: defaults::SCAN_IDLE_MS,
        get: |d| d.scan_idle_ms,
        set: |d, v| d.scan_idle_ms = v,
    },
    Setting {
        bound: defaults::SCAN_BATCH_MAX,
        get: |d| d.scan_batch_max,
        set: |d, v| d.scan_batch_max = v,
    },
    Setting {
        bound: defaults::JOURNAL_COPIES_MIN,
        get: |d| d.journal_copies_min,
        set: |d, v| d.journal_copies_min = v,
    },
    Setting {
        bound: defaults::JOURNAL_BATCH_FACTS_MAX,
        get: |d| d.journal_batch_facts_max,
        set: |d, v| d.journal_batch_facts_max = v,
    },
    Setting {
        bound: defaults::WRITE_ATTEMPTS_MAX,
        get: |d| d.write_attempts_max,
        set: |d, v| d.write_attempts_max = v,
    },
    Setting {
        bound: defaults::WINDOW_ENTRIES_MAX,
        get: |d| d.window_entries_max,
        set: |d, v| d.window_entries_max = v,
    },
    Setting {
        bound: defaults::QUEUE_SLOTS_MAX,
        get: |d| d.queue_slots_max,
        set: |d, v| d.queue_slots_max = v,
    },
    Setting {
        bound: defaults::INCOMING_SLOTS_MAX,
        get: |d| d.incoming_slots_max,
        set: |d, v| d.incoming_slots_max = v,
    },
    Setting {
        bound: defaults::PLACES_MAX,
        get: |d| d.places_max,
        set: |d, v| d.places_max = v,
    },
    Setting {
        bound: defaults::DOMAIN_NODES_MAX,
        get: |d| d.domain_nodes_max,
        set: |d, v| d.domain_nodes_max = v,
    },
];

/// Keys the feature branches are adding: known, not changeable yet.
const RESERVED_KEYS: &[(&str, &str)] = &[
    ("allow_unreachable_override", "policy"),
    ("approvers_min", "policy"),
    ("groups_max", "labels"),
    ("bandwidth_bytes_per_s", "bandwidth_cap"),
];

/// The counting level's key.
const COUNT_LEVEL: &str = "count_level";

/// The configuration as it is now.
pub struct LiveConfig {
    /// The engine's configuration with every change applied.
    pub engine: EngineConfig,
    /// The keys changed by a person, ever.
    pub changed: BTreeSet<String>,
    file: LinesFile,
}

impl LiveConfig {
    /// Opens the configuration journal at `path` and applies its changes to `engine`.
    pub fn open(path: &Path, mut engine: EngineConfig) -> io::Result<LiveConfig> {
        let (file, lines) = LinesFile::open(path)?;
        let mut changed = BTreeSet::new();
        for line in lines
            .iter()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        {
            let changes = line
                .get("changes")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for change in changes {
                let key = change
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                if let Some(new) = change.get("new") {
                    let _problem = apply(&mut engine.settings, &key, new);
                    let _new = changed.insert(key);
                }
            }
        }
        Ok(LiveConfig {
            engine,
            changed,
            file,
        })
    }
}

fn level_name(level: DomainLevel) -> &'static str {
    match level {
        DomainLevel::Site => "site",
        DomainLevel::Device => "device",
        DomainLevel::Volume => "volume",
    }
}

fn level_of(name: &str) -> Option<DomainLevel> {
    match name {
        "site" => Some(DomainLevel::Site),
        "device" => Some(DomainLevel::Device),
        "volume" => Some(DomainLevel::Volume),
        _ => None,
    }
}

/// The current value of `key`, when it is a setting.
fn value_of(draft: &SettingsDraft, key: &str) -> Option<Value> {
    if key == COUNT_LEVEL {
        return Some(json!(level_name(draft.count_level)));
    }
    SETTINGS
        .iter()
        .find(|setting| setting.bound.name == key)
        .map(|setting| json!((setting.get)(draft)))
}

/// Sets `key` to `value` in `draft`; the problem when it cannot.
fn apply(draft: &mut SettingsDraft, key: &str, value: &Value) -> Option<Value> {
    if key == COUNT_LEVEL {
        let Some(level) = value.as_str().and_then(level_of) else {
            return Some(json!({ "key": key, "problem": "wrong_type" }));
        };
        draft.count_level = level;
        return None;
    }
    if let Some((_, feature)) = RESERVED_KEYS.iter().find(|(reserved, _)| *reserved == key) {
        return Some(json!({ "key": key, "problem": "not_live", "feature": feature }));
    }
    if key.starts_with("place.") {
        return Some(json!({ "key": key, "problem": "not_live", "feature": "places_live" }));
    }
    let Some(setting) = SETTINGS.iter().find(|setting| setting.bound.name == key) else {
        return Some(json!({ "key": key, "problem": "unknown_key" }));
    };
    let Some(number) = value.as_u64() else {
        return Some(json!({ "key": key, "problem": "wrong_type" }));
    };
    (setting.set)(draft, number);
    None
}

/// The settings check's problems on the wire.
fn check_problems(draft: &SettingsDraft) -> Vec<Value> {
    let Err(problems) = Settings::check(draft) else {
        return Vec::new();
    };
    problems
        .into_iter()
        .map(|problem| match problem {
            SettingsProblem::OutOfRange { name, value } => {
                let bound = SETTINGS.iter().find(|setting| setting.bound.name == name);
                let min = bound.map(|setting| setting.bound.min);
                let max = bound.map(|setting| setting.bound.max);
                json!({ "key": name, "problem": "out_of_range", "value": value,
                    "min": min, "max": max })
            }
            SettingsProblem::Mismatch { rule } => {
                json!({ "key": null, "problem": "mismatch", "rule": rule })
            }
            _ => json!({ "key": null, "problem": "other" }),
        })
        .collect()
}

#[derive(Deserialize)]
struct PatchBody {
    settings: BTreeMap<String, Value>,
    person: String,
    reason: String,
}

impl Worker {
    /// The engine configuration in force.
    pub(crate) fn engine_config(&self) -> EngineConfig {
        self.shared.live().engine.clone()
    }

    pub(crate) fn config_get(&self) -> Value {
        let live = self.shared.live();
        let draft = &live.engine.settings;
        let source = |key: &str, value: u64, default: u64| {
            if live.changed.contains(key) {
                "changed"
            } else if value == default {
                "default"
            } else {
                "file"
            }
        };
        let mut settings: Vec<Value> = SETTINGS
            .iter()
            .map(|setting| {
                let (key, value) = (setting.bound.name, (setting.get)(draft));
                json!({ "key": key, "value": value, "default": setting.bound.default,
                "min": setting.bound.min, "max": setting.bound.max, "live": true,
                "source": source(key, value, setting.bound.default) })
            })
            .collect();
        let level_source = if live.changed.contains(COUNT_LEVEL) {
            "changed"
        } else {
            "file"
        };
        settings.push(
            json!({ "key": COUNT_LEVEL, "value": level_name(draft.count_level),
            "default": "device", "min": null, "max": null, "allowed": ["site", "device", "volume"],
            "live": true, "source": level_source }),
        );
        settings.sort_by(|left, right| left["key"].as_str().cmp(&right["key"].as_str()));
        json!({ "settings": settings })
    }

    pub(crate) fn config_patch(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: PatchBody = parse(body)?;
        if body.person.trim().is_empty() || body.reason.trim().is_empty() {
            return Err(ApiError::field("reason", "person and reason are required"));
        }
        let changes = self.checked_changes(&body.settings)?;
        if changes.is_empty() {
            return Ok(json!({ "changed": [] }));
        }
        self.record_changes(&body, &changes)?;
        self.reopen();
        let data = json!({ "reason": body.reason, "changes": changes });
        let _seq = self.emit("config.changed", data, Some(meta))?;
        Ok(json!({ "changed": changes }))
    }

    /// The changes `settings` asks, after checking them as a whole; nothing changes on error.
    fn checked_changes(&self, settings: &BTreeMap<String, Value>) -> Result<Vec<Value>, ApiError> {
        let mut draft = self.shared.live().engine.settings.clone();
        let mut problems = Vec::new();
        let mut changes = Vec::new();
        for (key, value) in settings {
            let old = value_of(&draft, key);
            match apply(&mut draft, key, value) {
                Some(problem) => problems.push(problem),
                None if old.as_ref() != Some(value) => {
                    changes.push(json!({ "key": key, "old": old, "new": value }));
                }
                None => {}
            }
        }
        problems.extend(check_problems(&draft));
        if !problems.is_empty() {
            let error = ApiError::new(Code::ConfigInvalid, "the change does not pass the check");
            return Err(error.with(json!({ "problems": problems })));
        }
        Ok(changes)
    }

    /// Writes the changes to the configuration journal, then makes them the configuration.
    fn record_changes(&mut self, body: &PatchBody, changes: &[Value]) -> Result<(), ApiError> {
        let mut live = self.shared.live();
        let line = json!({ "at_ms": now_ms(), "person": body.person, "reason": body.reason,
            "changes": changes });
        live.file.append(&line.to_string()).map_err(|error| {
            ApiError::new(Code::Internal, format!("config not written: {error}"))
        })?;
        for change in changes {
            let key = change["key"].as_str().unwrap_or_default().to_owned();
            if let Some(new) = change.get("new") {
                let _problem = apply(&mut live.engine.settings, &key, new);
            }
            let _new = live.changed.insert(key);
        }
        Ok(())
    }
}
