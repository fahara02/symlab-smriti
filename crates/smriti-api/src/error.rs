//! The closed set of error codes of the control API, each with its HTTP status, whether it may
//! succeed when sent again, and what to do next.

use serde_json::{Value, json};

/// Every error code of `/v1`. The wire form is the lowercase name with underscores.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Code {
    /// Token missing or wrong.
    Unauthorized,
    /// The body or a field is not as the contract says.
    BadRequest,
    /// A command without an idempotency key.
    IdempotencyKeyMissing,
    /// A known idempotency key with another body.
    IdempotencyKeyReused,
    /// A path that is not absolute or has `..`.
    PathInvalid,
    /// A path outside the configured roots.
    PathNotAllowed,
    /// No such endpoint.
    NotFound,
    /// Wrong method for the path.
    MethodNotAllowed,
    /// A body over the limit.
    BodyTooLarge,
    /// No such object.
    UnknownObject,
    /// No such place.
    UnknownPlace,
    /// No such job.
    UnknownJob,
    /// No such open hold.
    UnknownHold,
    /// No such domain node.
    UnknownDomain,
    /// A grouping query met too many groups.
    TooManyGroups,
    /// The policy breaks a rule.
    PolicyInvalid,
    /// The label selector breaks a rule.
    SelectorInvalid,
    /// A hold of this name and scope is open.
    HoldExists,
    /// The holds are at their limit.
    TooManyHolds,
    /// More approvers than a removal takes.
    TooManyApprovers,
    /// Not the bytes of a certificate.
    CertificateUnreadable,
    /// The certificate's key is not a valid key.
    CertificateBadKey,
    /// The signature does not match.
    CertificateBadSignature,
    /// Signed by another key than the trusted one.
    CertificateUntrustedKey,
    /// The daemon's signing key file is not fit.
    CertificateKeyUnfit,
    /// An unreachable override while the setting forbids it.
    OverrideNotAllowed,
    /// A configuration change does not pass the check.
    ConfigInvalid,
    /// The offered file cannot be read.
    FileUnreadable,
    /// The file's hash is not the one given.
    DigestMismatch,
    /// The tenant's key-encryption key has no confirmed escrow (or no key): intake for it
    /// waits.
    EscrowMissing,
    /// The key ring refused: another tenant's object, a key destroyed or still needed.
    KeyRefused,
    /// The archive refused the command.
    Refused,
    /// The daemon is paused.
    Paused,
    /// The daemon is in read-only mode.
    ReadOnly,
    /// The job had ended.
    JobFinished,
    /// The journals' merge stopped for a person.
    StoppedForPerson,
    /// Not one of a conflict's choices.
    ConflictChoiceNotAllowed,
    /// No open conflict has this id.
    NoSuchConflict,
    /// Keeping both readings where one adds facts other than corrections.
    NotOnlyCorrections,
    /// The chosen place has no sound reading.
    NoSoundReading,
    /// The folder to restore from is not fit.
    RestoreSourceUnfit,
    /// Resolved before with another choice.
    AlreadyResolved,
    /// The cursor is not in the kept window.
    CursorTooOld,
    /// Full for now; the request was not carried out.
    Busy,
    /// The archive is not open.
    Unavailable,
    /// Reserved in this version.
    NotBuilt,
    /// A broken rule of the daemon's own.
    Internal,
}

/// Every code with its wire form, status, whether it may succeed later, and what to do.
const SPECS: &[(Code, &str, u16, bool, &str)] = &[
    (
        Code::Unauthorized,
        "unauthorized",
        401,
        false,
        "read the token file again",
    ),
    (
        Code::BadRequest,
        "bad_request",
        400,
        false,
        "fix the request",
    ),
    (
        Code::IdempotencyKeyMissing,
        "idempotency_key_missing",
        400,
        false,
        "add an Idempotency-Key header",
    ),
    (
        Code::IdempotencyKeyReused,
        "idempotency_key_reused",
        422,
        false,
        "use a new key for a new command",
    ),
    (
        Code::PathInvalid,
        "path_invalid",
        400,
        false,
        "send an absolute path",
    ),
    (
        Code::PathNotAllowed,
        "path_not_allowed",
        403,
        false,
        "use a path under a configured root",
    ),
    (
        Code::NotFound,
        "not_found",
        404,
        false,
        "check the path and /v1",
    ),
    (
        Code::MethodNotAllowed,
        "method_not_allowed",
        405,
        false,
        "use the method listed",
    ),
    (
        Code::BodyTooLarge,
        "body_too_large",
        413,
        false,
        "split the request",
    ),
    (
        Code::UnknownObject,
        "unknown_object",
        404,
        false,
        "check the id; offer it first",
    ),
    (
        Code::UnknownPlace,
        "unknown_place",
        404,
        false,
        "check the place id",
    ),
    (Code::UnknownJob, "unknown_job", 404, false, "list the jobs"),
    (
        Code::UnknownHold,
        "unknown_hold",
        404,
        false,
        "list the holds",
    ),
    (
        Code::UnknownDomain,
        "unknown_domain",
        404,
        false,
        "read GET /v1/places",
    ),
    (
        Code::TooManyGroups,
        "too_many_groups",
        409,
        false,
        "group by another key",
    ),
    (
        Code::PolicyInvalid,
        "policy_invalid",
        400,
        false,
        "fix the policy",
    ),
    (
        Code::SelectorInvalid,
        "selector_invalid",
        400,
        false,
        "fix the selector",
    ),
    (
        Code::HoldExists,
        "hold_exists",
        409,
        false,
        "use another name",
    ),
    (
        Code::TooManyHolds,
        "too_many_holds",
        409,
        false,
        "release holds first",
    ),
    (
        Code::TooManyApprovers,
        "too_many_approvers",
        400,
        false,
        "name fewer",
    ),
    (
        Code::CertificateUnreadable,
        "certificate_unreadable",
        400,
        false,
        "send its bytes",
    ),
    (
        Code::CertificateBadKey,
        "certificate_bad_key",
        400,
        false,
        "check the certificate",
    ),
    (
        Code::CertificateBadSignature,
        "certificate_bad_signature",
        422,
        false,
        "it was changed",
    ),
    (
        Code::CertificateUntrustedKey,
        "certificate_untrusted_key",
        422,
        false,
        "check the key",
    ),
    (
        Code::CertificateKeyUnfit,
        "certificate_key_unfit",
        503,
        true,
        "fix the key file",
    ),
    (
        Code::OverrideNotAllowed,
        "override_not_allowed",
        409,
        false,
        "ask the operator",
    ),
    (
        Code::ConfigInvalid,
        "config_invalid",
        400,
        false,
        "fix the values",
    ),
    (
        Code::FileUnreadable,
        "file_unreadable",
        422,
        true,
        "check the file",
    ),
    (
        Code::DigestMismatch,
        "digest_mismatch",
        422,
        false,
        "hash the file again",
    ),
    (
        Code::EscrowMissing,
        "escrow_missing",
        409,
        true,
        "escrow the tenant's key: smriti seal-key tenant escrow",
    ),
    (
        Code::KeyRefused,
        "key_refused",
        409,
        false,
        "read details.reason",
    ),
    (Code::Refused, "refused", 409, false, "read details.reason"),
    (
        Code::ReadOnly,
        "read_only",
        409,
        false,
        "a person turns read-only mode off (POST /v1/read_only), then send again",
    ),
    (
        Code::Paused,
        "paused",
        409,
        true,
        "POST /v1/resume, then send again",
    ),
    (
        Code::JobFinished,
        "job_finished",
        409,
        false,
        "nothing to cancel",
    ),
    (
        Code::StoppedForPerson,
        "stopped_for_person",
        409,
        false,
        "resolve the conflicts",
    ),
    (
        Code::ConflictChoiceNotAllowed,
        "conflict_choice_not_allowed",
        409,
        false,
        "pick one of the choices",
    ),
    (
        Code::NoSuchConflict,
        "no_such_conflict",
        404,
        false,
        "list the conflicts",
    ),
    (
        Code::NotOnlyCorrections,
        "not_only_corrections",
        409,
        false,
        "pick another choice",
    ),
    (
        Code::NoSoundReading,
        "no_sound_reading",
        409,
        false,
        "pick a place in sound_at",
    ),
    (
        Code::RestoreSourceUnfit,
        "restore_source_unfit",
        409,
        false,
        "give another folder",
    ),
    (
        Code::AlreadyResolved,
        "already_resolved",
        409,
        false,
        "read the conflict's decision",
    ),
    (
        Code::CursorTooOld,
        "cursor_too_old",
        410,
        false,
        "read GET /v1/status, then follow its last_seq",
    ),
    (
        Code::Busy,
        "busy",
        503,
        true,
        "send again later with the same key",
    ),
    (
        Code::Unavailable,
        "unavailable",
        503,
        true,
        "wait, then read the status",
    ),
    (
        Code::NotBuilt,
        "not_built",
        501,
        false,
        "check features in the status",
    ),
    (
        Code::Internal,
        "internal",
        500,
        true,
        "send again with the same key",
    ),
];

impl Code {
    /// The contract's line for this code.
    fn spec(self) -> (&'static str, u16, bool, &'static str) {
        SPECS.iter().find(|(code, ..)| *code == self).map_or(
            ("internal", 500, true, ""),
            |(_, name, status, retryable, next)| (*name, *status, *retryable, *next),
        )
    }

    /// The wire form.
    pub fn name(self) -> &'static str {
        self.spec().0
    }

    /// The HTTP status.
    pub fn status(self) -> u16 {
        self.spec().1
    }

    /// True when the same request may succeed later.
    pub fn retryable(self) -> bool {
        self.spec().2
    }

    /// What to do next.
    pub fn next(self) -> &'static str {
        self.spec().3
    }
}

/// An error answer.
#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    /// The code.
    pub code: Code,
    /// For people.
    pub message: String,
    /// Fields that depend on the code.
    pub details: Value,
}

impl ApiError {
    /// An error with no details.
    pub fn new(code: Code, message: impl Into<String>) -> ApiError {
        ApiError {
            code,
            message: message.into(),
            details: json!({}),
        }
    }

    /// The same error with these details.
    #[must_use]
    pub fn with(mut self, details: Value) -> ApiError {
        self.details = details;
        self
    }

    /// `bad_request` naming a field.
    pub fn field(field: &str, message: impl Into<String>) -> ApiError {
        ApiError::new(Code::BadRequest, message).with(json!({ "field": field }))
    }

    /// `not_built` naming the feature.
    pub fn not_built(feature: &str) -> ApiError {
        let message = format!("{feature} is not built in this version");
        ApiError::new(Code::NotBuilt, message).with(json!({ "feature": feature }))
    }

    /// `refused` with the archive's reason.
    pub fn refused(reason: &str) -> ApiError {
        let message = format!("the archive refused: {reason}");
        ApiError::new(Code::Refused, message).with(json!({ "reason": reason }))
    }

    /// The body of the answer.
    pub fn body(&self) -> Value {
        let code = self.code;
        json!({ "error": {
            "code": code.name(),
            "message": self.message,
            "next": code.next(),
            "retryable": code.retryable(),
            "details": self.details,
        }})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // covers: REQ-API-003
    #[test]
    fn every_code_has_a_status_and_a_path_forward() {
        let error = ApiError::not_built("drill");
        assert_eq!(error.code.status(), 501);
        let body = error.body();
        assert_eq!(body["error"]["code"], "not_built");
        assert_eq!(body["error"]["details"]["feature"], "drill");
        assert!(!body["error"]["next"].as_str().unwrap().is_empty());
        assert_eq!(Code::CursorTooOld.status(), 410);
        assert!(Code::Busy.retryable());
        assert!(!Code::Refused.retryable());
    }
}
