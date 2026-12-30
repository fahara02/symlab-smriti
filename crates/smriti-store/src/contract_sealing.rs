//! The contract run with sealing on: any [`PlaceMaker`] wrapped so that every place it opens
//! is a [`SealedPlace`] with the same data keys.

use std::path::PathBuf;
use std::sync::Arc;

use crate::contract::{ContractSetup, PlaceMaker};
use crate::error::PlaceError;
use crate::seal::{FileKeys, SealedPlace};

/// Opens the places of `inner`, each sealed with the data keys of `keys`.
pub struct SealedMaker<M: PlaceMaker> {
    /// The maker of the places underneath.
    pub inner: M,
    /// The data keys (for a contract run, [`crate::MemoryKeys`]).
    pub keys: Arc<dyn FileKeys>,
}

impl<M: PlaceMaker> PlaceMaker for SealedMaker<M> {
    type Made = SealedPlace<M::Made>;

    fn open(&self, setup: ContractSetup) -> Result<Self::Made, PlaceError> {
        Ok(SealedPlace::new(self.inner.open(setup)?, self.keys.clone()))
    }

    fn view_folder(&self) -> PathBuf {
        self.inner.view_folder()
    }
}
