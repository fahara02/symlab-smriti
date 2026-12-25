//! The contract run with sealing on: any [`PlaceMaker`] wrapped so that every place it opens
//! is a [`SealedPlace`] with one key.

use std::path::PathBuf;

use crate::contract::{ContractSetup, PlaceMaker};
use crate::error::PlaceError;
use crate::seal::{SealKey, SealedPlace};

/// Opens the places of `inner`, each sealed with `key`.
pub struct SealedMaker<M: PlaceMaker> {
    /// The maker of the places underneath.
    pub inner: M,
    /// The key.
    pub key: SealKey,
}

impl<M: PlaceMaker> PlaceMaker for SealedMaker<M> {
    type Made = SealedPlace<M::Made>;

    fn open(&self, setup: ContractSetup) -> Result<Self::Made, PlaceError> {
        Ok(SealedPlace::new(self.inner.open(setup)?, self.key.clone()))
    }

    fn view_folder(&self) -> PathBuf {
        self.inner.view_folder()
    }
}
