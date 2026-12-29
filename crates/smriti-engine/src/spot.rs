//! One place as the engine holds it, and the opening of a configured place of any kind: a
//! folder, a folder whose copies are sealed, a removable volume, or an S3-compatible bucket
//! whose copies are always sealed. The engine opens places to run; the rebuild, the head
//! anchor's view and the resolution of conflicts open them to read the same way, so that a
//! sealed place's journal is read through its seal everywhere.

use std::fs;

use smriti_core::WishAnswer;
use smriti_layout::LayoutError;
use smriti_layout::native;
use smriti_store::{
    FolderPlace, FolderSetup, Place, PlaceError, PlaceLocation, RemovablePlace, S3Place, SealKey,
    SealedPlace,
};

use crate::config::PlaceSpec;
use crate::copies;
use crate::error::EngineError;
use crate::ids::store_place;
use crate::s3::{self, S3Refusal};

/// One place as the engine holds it.
pub(crate) struct Spot {
    /// How it was configured.
    pub spec: PlaceSpec,
    /// The place itself.
    pub store: Store,
    /// Whether the archive was told it is reachable.
    pub attached: bool,
}

/// The place a spot stands for.
pub(crate) enum Store {
    /// A folder place, open while the engine runs.
    Folder(FolderPlace),
    /// A removable volume: open while it is attached, none while it is away.
    Volume(Option<RemovablePlace>),
    /// A folder place whose copies are sealed (encryption at rest).
    Sealed(SealedPlace<FolderPlace>),
    /// An S3-compatible bucket; it holds sealed bytes only. Boxed: its client is larger than
    /// a folder place.
    Remote(Box<SealedPlace<S3Place>>),
}

impl Store {
    /// The place as copies and bookkeeping are read and written, when it is at hand: through
    /// the seal for a sealed place.
    pub fn place(&self) -> Option<&dyn Place> {
        match self {
            Store::Folder(folder) => Some(folder),
            Store::Volume(volume) => volume.as_ref().map(|volume| -> &dyn Place { volume }),
            Store::Sealed(sealed) => Some(sealed),
            Store::Remote(remote) => Some(remote.as_ref()),
        }
    }

    /// The folder place, or the folder place under the volume or the seal, when it is at hand;
    /// none for an S3 place, which has no folder.
    pub fn folder(&self) -> Option<&FolderPlace> {
        match self {
            Store::Folder(folder) => Some(folder),
            Store::Volume(volume) => volume.as_ref().map(RemovablePlace::folder),
            Store::Sealed(sealed) => Some(sealed.inner()),
            Store::Remote(_remote) => None,
        }
    }

    /// The id of the key that seals the place, if it is sealed.
    pub fn seal_key_id(&self) -> Option<[u8; 8]> {
        match self {
            Store::Sealed(sealed) => Some(sealed.key_id()),
            Store::Remote(remote) => Some(remote.key_id()),
            Store::Folder(_) | Store::Volume(_) => None,
        }
    }

    /// Removes what earlier runs left: temporary files at a folder, spool files of an S3
    /// place (on this host, never at the store).
    pub fn clean(&self) -> WishAnswer {
        match self {
            Store::Remote(remote) => match remote.inner().sweep_spool() {
                Ok(_count) => WishAnswer::Done,
                Err(error) => WishAnswer::Failed(copies::failure_of(&error)),
            },
            Store::Folder(_) | Store::Volume(_) | Store::Sealed(_) => copies::clean(self.folder()),
        }
    }
}

impl Spot {
    /// The place, when it is at hand.
    pub fn place(&self) -> Option<&dyn Place> {
        self.store.place()
    }

    /// The folder place, when the place has one and it is at hand.
    pub fn folder(&self) -> Option<&FolderPlace> {
        self.store.folder()
    }
}

/// Every store seen through the place interface, in order.
pub(crate) fn readers(stores: &[Store]) -> Vec<&dyn Place> {
    stores.iter().filter_map(Store::place).collect()
}

/// Opens the place `spec` names with holds of run `instance`. With `make` (the engine
/// opening), a folder or bucket that is not a place yet is made one, its id checked and the
/// native layout's declarations laid down, and a removable volume is left away until the host
/// says it is mounted. Without `make` (a reader), nothing is made and a removable volume's
/// folder is read as a folder. A sealed place is opened under its seal, its escrow checked.
pub(crate) fn open_store(
    spec: &PlaceSpec,
    instance: u64,
    make: bool,
) -> Result<Store, EngineError> {
    if let Some(s3_spec) = &spec.s3 {
        let refused = |refusal| EngineError::S3 {
            place: spec.id,
            refusal,
        };
        s3::check_place(spec).map_err(refused)?;
        let key = seal_key(spec, PlaceLocation::Remote)?;
        let key = key.ok_or_else(|| refused(S3Refusal::NotSealed))?;
        let remote = s3::open(spec, s3_spec, instance, make)?;
        return Ok(Store::Remote(Box::new(SealedPlace::new(remote, key))));
    }
    if make && spec.volume.is_some() {
        return Ok(Store::Volume(None));
    }
    let folder = open_folder(spec, instance, make)?;
    let key = seal_key(spec, PlaceLocation::Folder(&spec.root))?;
    Ok(match key {
        Some(key) => Store::Sealed(SealedPlace::new(folder, key)),
        None => Store::Folder(folder),
    })
}

/// Opens the folder place at `spec.root`; with `make`, makes the folder and the place if
/// needed, checks its id and lays down the native layout's declarations.
fn open_folder(spec: &PlaceSpec, instance: u64, make: bool) -> Result<FolderPlace, EngineError> {
    let place_error = |error| EngineError::Place {
        place: spec.id,
        error,
    };
    let setup = FolderSetup::new(instance);
    if !make {
        return FolderPlace::open(&spec.root, setup).map_err(place_error);
    }
    fs::create_dir_all(&spec.root).map_err(EngineError::home("create place folder"))?;
    let folder = match FolderPlace::open(&spec.root, setup.clone()) {
        Ok(folder) => Ok(folder),
        Err(PlaceError::NotAPlace) => FolderPlace::create(&spec.root, store_place(spec.id), setup),
        Err(error) => Err(error),
    }
    .map_err(place_error)?;
    if folder.id() != store_place(spec.id) {
        let found = folder.id();
        return Err(EngineError::WrongPlace {
            expected: spec.id,
            found,
        });
    }
    native::init(&folder).map_err(|error: LayoutError| EngineError::Layout(error))?;
    Ok(folder)
}

/// The seal key of a place whose spec names one, its escrow bundle checked: it must be there
/// and name the same key. None for a place without `seal_key`.
fn seal_key(spec: &PlaceSpec, location: PlaceLocation<'_>) -> Result<Option<SealKey>, EngineError> {
    let Some(path) = &spec.seal_key else {
        return Ok(None);
    };
    let place_error = |error| EngineError::Place {
        place: spec.id,
        error,
    };
    let key = SealKey::load(path, location).map_err(place_error)?;
    let Some(bundle) = &spec.seal_escrow else {
        let missing = PlaceError::Sealing(smriti_store::SealFault::EscrowMissing);
        return Err(place_error(missing));
    };
    smriti_store::check_escrow(bundle, &key, location).map_err(place_error)?;
    Ok(Some(key))
}
