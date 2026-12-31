//! Removal certificates: issued, signed with the operator's key, for the removals finished
//! since the last issue; listed per object; and verified with no archive present. The key
//! file is the operator's (`[api] certificate_key`), never on a place.

use serde::Deserialize;
use serde_json::{Value, json};
use smriti_core::{CalendarMs, DestroyedKey, SignedCertificate};
use smriti_engine::{CertificateError, verify_certificate_bytes};

use crate::changes::object_field;
use crate::error::{ApiError, Code};
use crate::events::now_ms;
use crate::ids::{hex, object_text, parse_hex, place_text};
use crate::reads::parse;
use crate::worker::{Meta, Worker};

#[derive(Deserialize)]
struct IssueBody {
    person: String,
}

#[derive(Deserialize)]
struct VerifyBody {
    certificate: String,
    trusted_key: Option<String>,
}

/// A certificate as the API shows it: its signed fields, its key, and its bytes in hex.
fn certificate_json(certificate: &SignedCertificate) -> Value {
    let body = &certificate.body;
    let removed: Vec<String> = body
        .removed_from
        .iter()
        .map(|place| place_text(*place))
        .collect();
    let shredded = !body.keys_destroyed.is_empty();
    let left: Vec<Value> = body
        .left
        .iter()
        .map(|copy| {
            let state = if shredded {
                "left, keys destroyed"
            } else {
                "left"
            };
            json!({
                "place": place_text(copy.place),
                "reason": format!("{:?}", copy.reason),
                "state": state,
            })
        })
        .collect();
    let keys: Vec<Value> = body.keys_destroyed.iter().map(destroyed_json).collect();
    let approvers: Vec<&str> = body
        .approvers
        .iter()
        .map(|person| person.as_str())
        .collect();
    json!({ "object": object_text(body.object), "public_key": hex(&certificate.public_key),
        "bytes": hex(&certificate.to_bytes()),
        "body": { "size": body.size.0, "cause": format!("{:?}", body.cause),
            "removed_from": removed, "left": left, "bytes_freed": body.bytes_freed.0,
            "approvers": approvers, "authorized_at_ms": body.authorized_at.0,
            "purge_started_at_ms": body.purge_started_at.0, "keys_destroyed": keys } })
}

/// A destroyed key as the API shows it: which key, its id and when.
fn destroyed_json(key: &DestroyedKey) -> Value {
    match key {
        DestroyedKey::DataKey { id, at } => {
            json!({ "key": "data_key", "id": hex(id), "at_ms": at.0 })
        }
        DestroyedKey::TenantKey { id, at } => {
            json!({ "key": "tenant_key", "id": hex(id), "at_ms": at.0 })
        }
        DestroyedKey::KeyCopyLeft { id, place } => {
            let place = place_text(*place);
            let state = format!("key copy left at {place}");
            json!({ "key": "key_copy_left", "id": hex(id), "place": place, "state": state })
        }
        DestroyedKey::KeyCopyRemoved { .. }
        | DestroyedKey::KeyCopyMayBeLeft { .. }
        | DestroyedKey::CopyMayBeLeft { .. }
        | DestroyedKey::ConfiguredPlacesOnly => place_json(key),
        _ => json!({ "key": "other" }),
    }
}

/// The copies of a destroyed key at places, as the API shows them.
fn place_json(key: &DestroyedKey) -> Value {
    match key {
        DestroyedKey::KeyCopyRemoved { id, place, at } => {
            let place = place_text(*place);
            let state = format!("key copy left at {place}, removed when it came back");
            json!({ "key": "key_copy_removed", "id": hex(id), "place": place,
                "at_ms": at.0, "state": state })
        }
        DestroyedKey::KeyCopyMayBeLeft { id, place } => {
            let place = place_text(*place);
            let state = format!("key copy may be left at {place}, no longer configured");
            json!({ "key": "key_copy_may_be_left", "id": hex(id), "place": place, "state": state })
        }
        DestroyedKey::CopyMayBeLeft { place } => {
            let place = place_text(*place);
            let state = format!("copy may be left at {place}, no longer configured");
            json!({ "key": "copy_may_be_left", "place": place, "state": state })
        }
        DestroyedKey::ConfiguredPlacesOnly => {
            json!({ "key": "configured_places_only", "state": "covers configured places only" })
        }
        DestroyedKey::DataKey { .. }
        | DestroyedKey::TenantKey { .. }
        | DestroyedKey::KeyCopyLeft { .. } => {
            json!({})
        }
        _ => json!({ "key": "other" }),
    }
}

/// The API's error for a certificate that does not verify.
fn verify_error(error: &CertificateError) -> ApiError {
    let (code, message) = match error {
        CertificateError::Unreadable(_) => (Code::CertificateUnreadable, "not a certificate"),
        CertificateError::BadKey => (Code::CertificateBadKey, "the key is not one"),
        CertificateError::BadSignature => {
            (Code::CertificateBadSignature, "the signature does not hold")
        }
        CertificateError::UntrustedKey => (Code::CertificateUntrustedKey, "signed by another key"),
        _ => (Code::Internal, "the certificate does not verify"),
    };
    ApiError::new(code, message)
}

impl Worker {
    /// `POST /v1/certificates/issue`.
    pub(crate) fn issue_certificates(
        &mut self,
        body: Value,
        meta: &Meta,
    ) -> Result<Value, ApiError> {
        let body: IssueBody = parse(body)?;
        if body.person.trim().is_empty() {
            return Err(ApiError::field("person", "required"));
        }
        let key_path = self.shared.config.certificate_key.clone().ok_or_else(|| {
            ApiError::new(Code::CertificateKeyUnfit, "no certificate_key configured")
        })?;
        let engine = self.engine_for_change()?;
        let key = engine
            .load_certificate_key(&key_path)
            .map_err(|error| ApiError::new(Code::CertificateKeyUnfit, format!("{error:?}")))?;
        let issued = engine.issue_certificates(&key, CalendarMs(now_ms()));
        let issued = match issued {
            Ok(issued) => issued,
            Err(error) => return Err(ApiError::new(Code::Internal, format!("{error:?}"))),
        };
        let certificates: Vec<Value> = issued.iter().map(certificate_json).collect();
        let data = json!({ "person": body.person, "issued": certificates.len() });
        let _seq = self.emit("certificates.issued", data, Some(meta))?;
        Ok(json!({ "certificates": certificates }))
    }

    /// `GET /v1/certificates?object=`.
    pub(crate) fn certificates_of(&mut self, object: &str) -> Result<Value, ApiError> {
        let object = object_field(object, "object")?;
        let engine = self.engine()?;
        let certificates = engine
            .certificates(object)
            .map_err(|error| ApiError::new(Code::Internal, format!("{error:?}")))?;
        let certificates: Vec<Value> = certificates.iter().map(certificate_json).collect();
        Ok(json!({ "certificates": certificates }))
    }
}

/// `POST /v1/certificates/verify`: needs no archive.
pub(crate) fn verify(body: Value) -> Result<Value, ApiError> {
    let body: VerifyBody = parse(body)?;
    let bytes =
        parse_hex(&body.certificate).ok_or_else(|| ApiError::field("certificate", "hex"))?;
    let trusted = match &body.trusted_key {
        None => None,
        Some(text) => {
            let key: [u8; 32] = parse_hex(text)
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or_else(|| ApiError::field("trusted_key", "64 hex digits"))?;
            Some(key)
        }
    };
    let certificate =
        verify_certificate_bytes(&bytes, trusted.as_ref()).map_err(|error| verify_error(&error))?;
    let mut answer = certificate_json(&certificate);
    if let Some(fields) = answer.as_object_mut() {
        let _earlier = fields.insert("valid".to_owned(), json!(true));
    }
    Ok(answer)
}
