//! The worker's governance commands: the policy's approvers, removals asked by people
//! (approvers counted, unreachable copies only with the override allowed), the holding area
//! (cancel a waiting removal, purge those whose wait has ended), and the override setting.
//! Each is the engine's `govern`, journaled, or with `dry_run` its dry run.

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::{
    CalendarMs, GovernError, GovernanceCommand, GovernanceKey, LeftOutReason, PersonId,
    PersonOverride, Policy, Reason, RemovalAsk, RemovalCause,
};
use smriti_engine::{GovernOutcome, GovernanceError};

use crate::changes::object_field;
use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::ids::{object_text, parse_place, place_text};
use crate::reads::parse;
use crate::worker::{Governed, Meta, Worker};

#[derive(Deserialize)]
struct PolicyIn {
    approvers_min: u8,
    #[serde(default)]
    rules: Vec<Value>,
}

#[derive(Deserialize)]
struct PolicyBody {
    policy: PolicyIn,
    person: String,
    reason: String,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct CauseIn {
    kind: String,
    place: Option<String>,
}

#[derive(Deserialize)]
struct OverrideIn {
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct RequestBody {
    object: String,
    cause: CauseIn,
    approvers: Vec<String>,
    unreachable_override: Option<OverrideIn>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct CancelBody {
    object: String,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct RetentionBody {
    object: String,
    until_ms: u64,
    person: String,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct SettingBody {
    key: String,
    value: u64,
    person: String,
    reason: String,
}

#[derive(Deserialize)]
struct AllowBody {
    allowed: bool,
    person: String,
    reason: String,
}

fn person(text: &str) -> Result<PersonId, ApiError> {
    PersonId::new(text).map_err(|problem| ApiError::field("person", format!("{problem:?}")))
}

fn reason(text: &str) -> Result<Reason, ApiError> {
    Reason::new(text).map_err(|problem| ApiError::field("reason", format!("{problem:?}")))
}

/// The wire name of why an object was left out.
fn left_out_name(reason: LeftOutReason) -> &'static str {
    match reason {
        LeftOutReason::UnknownObject => "unknown_object",
        LeftOutReason::UnknownPlace => "unknown_place",
        LeftOutReason::Held => "held",
        LeftOutReason::Protected => "protected",
        LeftOutReason::NoRetention => "no_retention",
        LeftOutReason::RetentionNotEnded => "retention_not_ended",
        LeftOutReason::AlreadyAuthorized => "already_authorized",
        LeftOutReason::TooFewApprovers => "too_few_approvers",
        LeftOutReason::CopyUnreachable => "copy_unreachable",
        LeftOutReason::NoCopyThere => "no_copy_there",
        LeftOutReason::OfflineOnlyPlace => "offline_only_place",
        LeftOutReason::LeaveNotYet => "leave_not_yet",
        LeftOutReason::TooFewCopiesElsewhere => "too_few_copies_elsewhere",
        LeftOutReason::NoOfflineCopyElsewhere => "no_offline_copy_elsewhere",
        LeftOutReason::BelowPolicy => "below_policy",
        LeftOutReason::NothingToRemove => "nothing_to_remove",
    }
}

/// An outcome as the API shows it.
fn outcome_json(outcome: &GovernOutcome) -> Value {
    let approvals: Vec<Value> = outcome
        .approvals
        .iter()
        .map(|(object, place)| {
            json!({
                "object": object_text(*object),
                "place": place_text(*place),
            })
        })
        .collect();
    let left_out: Vec<Value> = outcome
        .left_out
        .iter()
        .map(|left| {
            json!({
                "object": object_text(left.object),
                "reason": left_out_name(left.reason),
            })
        })
        .collect();
    json!({ "facts": outcome.facts, "approvals": approvals, "left_out": left_out })
}

impl Worker {
    /// Carries out one governance command.
    pub(crate) fn carry_governed(
        &mut self,
        command: Governed,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        match command {
            Governed::PolicySet(body) => self.set_policy(body, meta),
            Governed::PolicyGet => self.get_policy(),
            Governed::AllowUnreachable(body) => self.allow_unreachable(body, meta),
            Governed::Request(body) => self.request_removal(body, meta),
            Governed::Cancel(body) => self.cancel_removal(body, meta),
            Governed::PurgeDue(_) => self.purge_due(meta),
            Governed::Retention(body) => self.set_retention(body, meta),
            Governed::Due(today) => self.due(today),
            Governed::Issue(body) => self.issue_certificates(body, meta),
            Governed::Setting(body) => self.governance_setting(body, meta),
            Governed::Certificates(object) => self.certificates_of(&object),
        }
    }

    /// Runs governance commands and answers the outcome; with `kind` none, their dry run.
    fn govern(
        &mut self,
        commands: &[GovernanceCommand],
        kind: Option<&str>,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        let today = CalendarMs(now_ms());
        let engine = self.engine_for_change()?;
        let Some(kind) = kind else {
            let report = engine.dry_run(commands, today);
            return report
                .map(|report| json!({ "dry_run": format!("{report:?}") }))
                .map_err(|error| self.governance_error(error));
        };
        let outcome = match engine.govern(commands, today) {
            Ok(outcome) => outcome,
            Err(error) => return Err(self.governance_error(error)),
        };
        let data = outcome_json(&outcome);
        let _seq = self.emit(kind, data.clone(), Some(meta))?;
        Ok(data)
    }

    fn governance_error(&mut self, error: GovernanceError) -> ApiError {
        match error {
            GovernanceError::Plan(GovernError::OverrideNotAllowed) => ApiError::new(
                Code::OverrideNotAllowed,
                "the unreachable override is not allowed by the policy",
            ),
            GovernanceError::Plan(GovernError::Policy(problem)) => {
                ApiError::new(Code::PolicyInvalid, format!("policy invalid: {problem:?}"))
                    .with(json!({ "problem": format!("{problem:?}") }))
            }
            GovernanceError::Plan(problem) => {
                ApiError::new(Code::BadRequest, format!("governance refused: {problem:?}"))
                    .with(json!({ "problem": format!("{problem:?}") }))
            }
            GovernanceError::Refused(answer) => {
                ApiError::new(Code::Refused, format!("the archive refused: {answer:?}"))
            }
            GovernanceError::Engine(error) => self.engine_error(error),
            GovernanceError::Index(error) => ApiError::new(Code::Internal, format!("{error:?}")),
            GovernanceError::KeyFile(error) => ApiError::new(Code::Internal, format!("{error:?}")),
            _ => ApiError::new(Code::Internal, "governance failed"),
        }
    }

    pub(crate) fn set_policy(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: PolicyBody = parse(body)?;
        if !body.policy.rules.is_empty() {
            return Err(ApiError::not_built("policy_rules"));
        }
        let policy = Policy {
            rules: Vec::new(),
            approvers_min: body.policy.approvers_min,
        };
        let command = GovernanceCommand::SetPolicy {
            policy,
            by: person(&body.person)?,
            reason: reason(&body.reason)?,
        };
        self.govern(&[command], (!body.dry_run).then_some("policy.set"), meta)
    }

    pub(crate) fn get_policy(&mut self) -> Result<Value, ApiError> {
        let engine = self.engine()?;
        let book = engine.governance();
        let policy = book.policy();
        Ok(json!({
            "policy": { "approvers_min": policy.approvers_min, "rules": policy.rules.len() },
            "allow_unreachable_override": book.allow_unreachable_override(),
        }))
    }

    pub(crate) fn request_removal(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: RequestBody = parse(body)?;
        let object = object_field(&body.object, "object")?;
        let cause = match (body.cause.kind.as_str(), &body.cause.place) {
            ("end_of_retention", None) => RemovalCause::EndOfRetention,
            ("leave_place", Some(place)) => RemovalCause::LeavePlace(
                parse_place(place).ok_or_else(|| ApiError::field("cause.place", "not a UUID"))?,
            ),
            _ => {
                return Err(ApiError::field(
                    "cause",
                    "end_of_retention, or leave_place with a place",
                ));
            }
        };
        let approvers = body
            .approvers
            .iter()
            .map(|text| person(text))
            .collect::<Result<Vec<_>, _>>()?;
        let unreachable_override = match &body.unreachable_override {
            None => None,
            Some(given) => Some(PersonOverride {
                by: person(&given.person)?,
                reason: reason(&given.reason)?,
            }),
        };
        let ask = RemovalAsk {
            object,
            cause,
            approvers,
            unreachable_override,
        };
        self.govern(
            &[GovernanceCommand::Remove(ask)],
            (!body.dry_run).then_some("removal.requested"),
            meta,
        )
    }

    pub(crate) fn cancel_removal(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: CancelBody = parse(body)?;
        let object = object_field(&body.object, "object")?;
        let command = GovernanceCommand::CancelRemoval {
            object,
            by: person(&body.person)?,
            reason: reason(&body.reason)?,
        };
        self.govern(&[command], Some("removal.cancelled"), meta)
    }

    pub(crate) fn purge_due(&mut self, meta: &Meta) -> Result<Value, ApiError> {
        self.govern(&[GovernanceCommand::PurgeDue], Some("removal.purged"), meta)
    }

    pub(crate) fn set_retention(&mut self, body: Value, meta: &Meta) -> Result<Value, ApiError> {
        let body: RetentionBody = parse(body)?;
        let object = object_field(&body.object, "object")?;
        let command = GovernanceCommand::SetRetention {
            object,
            until: CalendarMs(body.until_ms),
            by: person(&body.person)?,
        };
        self.govern(&[command], (!body.dry_run).then_some("retention.set"), meta)
    }

    /// Objects whose retention has ended by `today` (the daemon's clock when none).
    pub(crate) fn due(&mut self, today: Option<u64>) -> Result<Value, ApiError> {
        let today = CalendarMs(today.unwrap_or_else(now_ms));
        let engine = self.engine_for_change()?;
        let rows: Vec<Value> = engine
            .due(today)
            .iter()
            .map(|row| {
                json!({ "until_ms": row.until.0, "object": object_text(row.object),
                    "held": row.held, "authorized": row.authorized })
            })
            .collect();
        Ok(json!({ "rows": rows }))
    }

    /// `POST /v1/policy/setting`: one governance setting, checked against its limits.
    pub(crate) fn governance_setting(
        &mut self,
        body: Value,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        let body: SettingBody = parse(body)?;
        let key = match body.key.as_str() {
            "holds_max" => GovernanceKey::HoldsMax,
            "approvers_max" => GovernanceKey::ApproversMax,
            "rules_max" => GovernanceKey::RulesMax,
            "picture_copies_min" => GovernanceKey::PictureCopiesMin,
            "picture_media_min" => GovernanceKey::PictureMediaMin,
            "picture_off_site_min" => GovernanceKey::PictureOffSiteMin,
            "purge_wait_ms" => GovernanceKey::PurgeWaitMs,
            _ => return Err(ApiError::field("key", "not a governance setting")),
        };
        let command = GovernanceCommand::SetSetting {
            key,
            value: body.value,
            by: person(&body.person)?,
            reason: reason(&body.reason)?,
        };
        self.govern(&[command], Some("policy.setting"), meta)
    }

    pub(crate) fn allow_unreachable(
        &mut self,
        body: Value,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        let body: AllowBody = parse(body)?;
        let command = GovernanceCommand::SetUnreachableOverride {
            allowed: body.allowed,
            by: person(&body.person)?,
            reason: reason(&body.reason)?,
        };
        self.govern(&[command], Some("policy.unreachable_override"), meta)
    }
}
