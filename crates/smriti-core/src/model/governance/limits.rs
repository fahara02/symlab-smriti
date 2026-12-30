//! The limits a governance fact keeps before it is journaled: everything it holds within its
//! bounds, and every list that is read back in order written in order, so a journaled fact
//! always reads back.

use crate::model::governance::certificate::{CertificateBody, LeftCopy, RemovalAuthorization};
use crate::model::governance::fact::{GovernanceFact, HoldScope};

/// Places in one authorization or certificate at most.
pub const PLACES_MAX: usize = 64;
/// Approvers of one removal at most.
pub const APPROVERS_MAX: usize = 16;
/// The most destroyed keys one certificate names: the object's data key, its tenant's KEKs and
/// the places that kept a copy of the data key.
pub const KEYS_DESTROYED_MAX: usize = 80;

impl GovernanceFact {
    /// Checks the fact's limits; the text names the first one broken.
    ///
    /// # Errors
    /// When a part is out of its limits or a list is not strictly in order.
    pub fn check(&self) -> Result<(), &'static str> {
        match self {
            GovernanceFact::PolicySet { policy, .. } => {
                policy.check().map_err(|_| "a policy out of its limits")
            }
            GovernanceFact::HoldSet { scope, .. } | GovernanceFact::HoldReleased { scope, .. } => {
                match scope {
                    HoldScope::Object(_) => Ok(()),
                    HoldScope::Selector(selector) => {
                        selector.check().map_err(|_| "a selector out of its limits")
                    }
                }
            }
            GovernanceFact::RemovalAuthorized { authorization, .. } => {
                check_authorization(authorization)
            }
            GovernanceFact::CertificateIssued { certificate } => check_body(&certificate.body),
            GovernanceFact::RetentionSet { .. }
            | GovernanceFact::OverrideSetting { .. }
            | GovernanceFact::RemovalCancelled { .. }
            | GovernanceFact::PurgeStarted { .. } => Ok(()),
            GovernanceFact::SettingSet { key, value, .. } => {
                key.check(*value).map_err(|_| "a setting out of its range")
            }
        }
    }
}

/// Checks an authorization's lists.
fn check_authorization(authorization: &RemovalAuthorization) -> Result<(), &'static str> {
    check_lists(
        (&authorization.places, &authorization.left),
        &authorization.approvers,
    )
}

/// Checks a certificate's lists.
fn check_body(body: &CertificateBody) -> Result<(), &'static str> {
    if body.keys_destroyed.len() > KEYS_DESTROYED_MAX {
        return Err("too many destroyed keys in a certificate");
    }
    check_lists((&body.removed_from, &body.left), &body.approvers)
}

/// Checks the lengths and the order of the lists of a removal.
fn check_lists<P: Ord>(
    (places, left): (&[P], &[LeftCopy]),
    approvers: &[crate::model::governance::words::PersonId],
) -> Result<(), &'static str> {
    if places.len().saturating_add(left.len()) > PLACES_MAX {
        return Err("too many places in a removal");
    }
    if approvers.len() > APPROVERS_MAX {
        return Err("too many approvers in a removal");
    }
    let places_in_order = strictly_increasing(places.iter());
    let left_in_order = strictly_increasing(left.iter().map(|copy| copy.place));
    if !places_in_order || !left_in_order {
        return Err("places of a removal not in order or not distinct");
    }
    if !strictly_increasing(approvers.iter()) {
        return Err("approvers of a removal not in order or not distinct");
    }
    Ok(())
}

/// True when every item is above the one before.
fn strictly_increasing<T: Ord>(items: impl Iterator<Item = T>) -> bool {
    let mut before: Option<T> = None;
    for item in items {
        if before.as_ref().is_some_and(|previous| *previous >= item) {
            return false;
        }
        before = Some(item);
    }
    true
}
