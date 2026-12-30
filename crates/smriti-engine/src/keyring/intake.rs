//! Intake under per-object keys: before an offer, the object's tenant is admitted (its KEK
//! escrowed, the object's data key not another tenant's); before a sealed place writes an
//! object's files, the key ring is told the object's folder and tenant. An archive with no
//! sealed place admits every offer as before.

use smriti_core::{Answer, Label, LabelChange, ObjectId};
use smriti_layout::native;

use super::refusal::KeyError;
use super::tenant::{TENANT_LABEL, TenantName};
use crate::engine::Engine;
use crate::error::EngineError;
use crate::ids::layout_object;
use crate::pickup::Offer;

/// The tenant a `tenant` label among `labels` names: none without one, refused when its value
/// is not a tenant's name.
pub(crate) fn tenant_of(labels: &[Label]) -> Result<Option<TenantName>, KeyError> {
    let Some(label) = labels.iter().find(|label| label.key == TENANT_LABEL) else {
        return Ok(None);
    };
    TenantName::new(&label.value)
        .map(Some)
        .ok_or_else(|| KeyError::TenantInvalid(label.value.clone()))
}

impl Engine {
    /// True when some place seals with the home's data keys.
    pub(crate) fn seals(&self) -> bool {
        self.spots
            .iter()
            .any(|spot| spot.spec.tenant_keys.is_some())
    }

    /// Admits `object` for intake as `tenant`'s (none: the tenant its data key already has, or
    /// the archive's): refused while that tenant's KEK has no confirmed escrow
    /// (`escrow_missing`), or when its data key is another tenant's (`tenant_mismatch`).
    pub(crate) fn admit(
        &self,
        object: ObjectId,
        tenant: Option<TenantName>,
    ) -> Result<(), EngineError> {
        if !self.seals() {
            return Ok(());
        }
        let tenant = match tenant {
            Some(tenant) => tenant,
            None => self
                .keys
                .entry_of(&object.0)
                .map_err(EngineError::Keys)?
                .map_or_else(TenantName::archive, |entry| entry.tenant),
        };
        self.keys.admit(object.0, tenant).map_err(EngineError::Keys)
    }

    /// Offers one object, as its data key's tenant or the archive's when it has none yet. A
    /// full intake is emptied first by running; an offer the archive refuses leaves the
    /// pick-up place.
    pub fn offer(&mut self, offer: Offer) -> Result<Answer, EngineError> {
        self.admit(offer.object(), None)?;
        self.offer_admitted(offer)
    }

    /// Names the folder of `object` to the key ring before a sealed place writes its files,
    /// with the tenant of its `tenant` label, if it has one.
    pub(crate) fn prepare_keys(&self, object: ObjectId) {
        if !self.seals() {
            return;
        }
        let folder = native::object_folder(&layout_object(object));
        let tenant = tenant_of(&self.labels(object)).ok().flatten();
        self.keys.prepare(object.0, folder, tenant);
    }

    /// Refuses a change of labels that would name another tenant than the one the object's
    /// data key belongs to (`tenant_mismatch`): the tenant is fixed when the key is made.
    pub(crate) fn check_tenant_kept(&self, change: &LabelChange) -> Result<(), EngineError> {
        if !self.seals() {
            return Ok(());
        }
        let entry = self
            .keys
            .entry_of(&change.object.0)
            .map_err(EngineError::Keys)?;
        let Some(entry) = entry else {
            return Ok(());
        };
        let set = tenant_of(&change.set).map_err(EngineError::Keys)?;
        let unset = change.unset.iter().any(|key| key == TENANT_LABEL);
        let kept = match set {
            Some(tenant) => tenant == entry.tenant,
            None => !unset || entry.tenant.is_archive(),
        };
        if kept {
            return Ok(());
        }
        Err(EngineError::Keys(KeyError::TenantMismatch {
            object: change.object,
            holder: entry.tenant,
        }))
    }

    /// The tenant an offer's labels name, refused when not a tenant's name.
    pub(crate) fn tenant_in(labels: &[Label]) -> Result<Option<TenantName>, EngineError> {
        tenant_of(labels).map_err(EngineError::Keys)
    }
}
