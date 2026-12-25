//! Holds and removal at an S3-compatible place. A hold is always a duration in this running
//! instance's table, on its monotonic clock, as at every place. Where configured, the store is
//! asked to lock the object too (a legal hold, or a retention period until the hold's end plus
//! a margin), so that nobody, this program after a restart included, removes it meanwhile. A
//! removal deletes the exact version (a bare delete would leave the bytes behind a marker), and
//! a store that refuses while the object is locked (stores answer this with different codes:
//! 403 `AccessDenied`, 400 `InvalidRequest`) answers [`Refusal::LockedAtStore`] once the lock
//! was read back from the store.

use std::time::Duration;

use super::put::delete_version;
use super::request::{Call, content_md5, status_error, success, success_text};
use super::{RetentionMode, S3Place, StoreLock};
use crate::error::{PlaceError, Refusal, RemoteFault, StoreCode};
use crate::ids::Mono;
use crate::key::Key;
use crate::place::{HoldTicket, Place, Removed};
use crate::remote::wall::{iso_date, parse_iso_date};
use crate::remote::xml;

/// The namespace of S3's XML bodies.
const NAMESPACE: &str = "http://s3.amazonaws.com/doc/2006-03-01/";

/// Grants a hold on `key` for `duration`, and asks the store to lock it where configured.
pub fn hold(place: &S3Place, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError> {
    let (_size, version) = place.stat(key)?;
    let now = place.now();
    let ticket = place.lock_holds()?.grant(key, now, duration)?;
    match place.setup.lock {
        StoreLock::Off => {}
        StoreLock::LegalHold => {
            set_legal_hold(place, &Version::of(key, version.as_deref()), true)?;
            let _new = place.lock_legal()?.insert(key.clone());
        }
        StoreLock::Retention { mode, margin } => {
            let until = place
                .setup
                .wall
                .unix_seconds()
                .saturating_add(duration.saturating_add(margin).as_secs())
                .saturating_add(1);
            extend_retention(place, &Version::of(key, version.as_deref()), mode, until)?;
        }
    }
    Ok(ticket)
}

/// Removes `key` if no hold of this instance is active, the deadline has not come, and the
/// store does not lock it.
pub fn remove(place: &S3Place, key: &Key, before: Mono) -> Result<Removed, PlaceError> {
    // The table stays locked until the object is gone, so no hold is granted meanwhile.
    let mut holds = place.lock_holds()?;
    let now = place.now();
    if holds.held_for(key, now).is_some() {
        return Err(PlaceError::Refused(Refusal::Held));
    }
    if now >= before {
        return Err(PlaceError::Refused(Refusal::DeadlinePassed));
    }
    let version = match place.stat(key) {
        Ok((_size, version)) => version,
        Err(PlaceError::NotFound(_)) => return Ok(Removed::AlreadyAbsent),
        Err(error) => return Err(error),
    };
    let mut legal = place.lock_legal()?;
    if legal.contains(key) {
        set_legal_hold(place, &Version::of(key, version.as_deref()), false)?;
        let _lifted = legal.remove(key);
    }
    drop(legal);
    let deleted = delete_version(place, key, version.as_deref());
    drop(holds);
    match deleted {
        Ok(()) => Ok(Removed::Done),
        Err(error @ PlaceError::Remote(RemoteFault::Status { .. })) => {
            if locked_at_store(place, &Version::of(key, version.as_deref()))? {
                Err(PlaceError::Refused(Refusal::LockedAtStore))
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

/// Whether the store keeps the object under a legal hold or a retention that has not passed.
fn locked_at_store(place: &S3Place, version: &Version<'_>) -> Result<bool, PlaceError> {
    let now = place.setup.wall.unix_seconds();
    if retained_until(place, version.key, version.id)?.is_some_and(|until| until > now) {
        return Ok(true);
    }
    let name = place.object_name(version.key);
    let owned = version_query(version.id, "legal-hold");
    let query: Vec<(&str, &str)> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let response = place.client.call(Call::bare("GET", Some(&name), &query))?;
    if !(200..300).contains(&response.status) {
        let _no_hold = status_error(response);
        return Ok(false);
    }
    let text = success_text(response)?;
    Ok(xml::first(&text, "Status").as_deref() == Some("ON"))
}

fn version_query(version: Option<&str>, what: &'static str) -> Vec<(&'static str, String)> {
    let mut query = vec![(what, String::new())];
    if let Some(id) = version {
        query.push(("versionId", id.to_owned()));
    }
    query
}

/// One version of an object: the key and, where the bucket keeps versions, the version id.
#[derive(Clone, Copy)]
struct Version<'a> {
    key: &'a Key,
    id: Option<&'a str>,
}

impl<'a> Version<'a> {
    fn of(key: &'a Key, id: Option<&'a str>) -> Self {
        Version { key, id }
    }
}

fn set_legal_hold(place: &S3Place, version: &Version<'_>, on: bool) -> Result<(), PlaceError> {
    let status = if on { "ON" } else { "OFF" };
    let body = format!("<LegalHold xmlns=\"{NAMESPACE}\"><Status>{status}</Status></LegalHold>");
    send_lock_body(place, version, "legal-hold", body.as_bytes())
}

/// Sets a retention until `until`, unless the object is already kept as long or longer.
fn extend_retention(
    place: &S3Place,
    version: &Version<'_>,
    mode: RetentionMode,
    until: u64,
) -> Result<(), PlaceError> {
    if retained_until(place, version.key, version.id)?.is_some_and(|kept| kept >= until) {
        return Ok(());
    }
    let mode = match mode {
        RetentionMode::Governance => "GOVERNANCE",
        RetentionMode::Compliance => "COMPLIANCE",
    };
    let body = format!(
        "<Retention xmlns=\"{NAMESPACE}\"><Mode>{mode}</Mode>\
         <RetainUntilDate>{}</RetainUntilDate></Retention>",
        iso_date(until)
    );
    send_lock_body(place, version, "retention", body.as_bytes())
}

/// The moment the store keeps the object until, if it has a retention.
pub fn retained_until(
    place: &S3Place,
    key: &Key,
    version: Option<&str>,
) -> Result<Option<u64>, PlaceError> {
    let name = place.object_name(key);
    let owned = version_query(version, "retention");
    let query: Vec<(&str, &str)> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let response = place.client.call(Call::bare("GET", Some(&name), &query))?;
    if response.status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&response.status) {
        let error = status_error(response);
        let unlocked = matches!(
            error,
            PlaceError::Remote(RemoteFault::Status {
                code: StoreCode::NoLockOnObject | StoreCode::ObjectLockNotConfigured,
                ..
            })
        );
        return if unlocked { Ok(None) } else { Err(error) };
    }
    let text = success_text(response)?;
    Ok(xml::first(&text, "RetainUntilDate").and_then(|date| parse_iso_date(&date)))
}

fn send_lock_body(
    place: &S3Place,
    version: &Version<'_>,
    what: &'static str,
    body: &[u8],
) -> Result<(), PlaceError> {
    let name = place.object_name(version.key);
    let owned = version_query(version.id, what);
    let query: Vec<(&str, &str)> = owned.iter().map(|(n, v)| (*n, v.as_str())).collect();
    let mut call = Call::with_bytes("PUT", Some(&name), &query, body);
    call.headers
        .push(("content-md5".to_owned(), content_md5(body)));
    success(place.client.call(call)?)
}
