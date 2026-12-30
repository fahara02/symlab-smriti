//! Sealing at a place: encryption at rest, off unless a place is wrapped in a [`SealedPlace`].
//! Every file is sealed on its own, in chunks. New files are sealed in format 2: AES-256-GCM
//! under a key derived from the data key the host gives through [`FileKeys`] (one per object,
//! one for the archive's bookkeeping), so the place holds ciphertext only and never a key.
//! Files sealed in format 1 by a place's own key (XChaCha20-Poly1305) are still read when the
//! place is given that key; nothing new is sealed that way. The identity stays the SHA-256 of
//! the plain bytes: receipts, listings and `head` speak of the plain file, and the read-back
//! after writing opens the sealed file and compares the plain hash.

mod data_key;
mod escrow;
mod format_v1;
mod format_v2;
mod key;
mod stream;

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::digest;
use crate::error::{CloneRefusal, PlaceError, SealFault};
use crate::ids::{Mono, PlaceId, Sha256Bytes};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Cloned, Head, HoldStatus, HoldTicket, ListEnd, Listed, Place, Receipt, Removed,
};

pub use data_key::{
    DATA_KEY_ID_BYTES, DataKey, DataKeyId, FileKey, FileKeys, MemoryKeys, Owner, WRAPPED_KEY_BYTES,
    open_description, seal_description, unwrap_data_key, wrap_data_key,
};
pub use escrow::{
    ESCROW_FILE_HEADER, EscrowCost, PASSPHRASE_BYTES_MIN, Passphrase, check_escrow, escrow_key_id,
    open_escrow, restore_key_file, write_escrow, write_escrow_with,
};
pub use format_v1::MAGIC_V1;
pub use format_v2::MAGIC_V2;
pub use key::{KEY_FILE_HEADER, PlaceLocation, SealKey, write_key_file, write_new_key_file};
pub use stream::{CHUNK_BYTES, OpeningReader, SealingReader, plain_size};

use format_v1::FormatOne;
use format_v2::FormatTwo;
use stream::ChunkCipher;

/// Bytes hashed at a time while opening.
const HASH_BUFFER_BYTES: u32 = 65_536;

/// A place whose files are sealed before they reach it.
pub struct SealedPlace<P: Place> {
    inner: P,
    keys: Option<Arc<dyn FileKeys>>,
    legacy: Option<SealKey>,
}

impl<P: Place> SealedPlace<P> {
    /// Seals every file written to `inner` in format 2 with the data keys `keys` gives.
    pub fn new(inner: P, keys: Arc<dyn FileKeys>) -> SealedPlace<P> {
        SealedPlace {
            inner,
            keys: Some(keys),
            legacy: None,
        }
    }

    /// A place that only reads files sealed in format 1 with the place's old `key`: every
    /// write is refused with [`SealFault::NoDataKeys`].
    pub fn read_only_legacy(inner: P, key: SealKey) -> SealedPlace<P> {
        SealedPlace {
            inner,
            keys: None,
            legacy: Some(key),
        }
    }

    /// The same place, reading files sealed in format 1 with the place's old `key` too.
    #[must_use]
    pub fn with_legacy_key(mut self, key: SealKey) -> SealedPlace<P> {
        self.legacy = Some(key);
        self
    }

    /// The id of the place's old key (format 1), if it was given one.
    pub fn legacy_key_id(&self) -> Option<[u8; 8]> {
        self.legacy.as_ref().map(SealKey::id)
    }

    /// The place underneath, which holds the sealed bytes.
    pub fn inner(&self) -> &P {
        &self.inner
    }

    /// The size and plain SHA-256 of the object at `key`, opened and hashed.
    pub fn plain_digest(&self, key: &Key) -> Result<(u64, Sha256Bytes), PlaceError> {
        let mut reader = self.open_reader(key)?;
        digest::sha256_of(&mut reader, HASH_BUFFER_BYTES).map_err(opening_error)
    }

    fn open_reader(&self, key: &Key) -> Result<OpeningReader, PlaceError> {
        let mut sealed = self.inner.get(key)?;
        let header = stream::read_header(&mut sealed).map_err(opening_error)?;
        let cipher = self.opening_cipher(&header, key)?;
        Ok(OpeningReader::new(sealed, cipher))
    }

    /// The cipher for the file at `key` whose header is `header`: format 2 by the data key it
    /// names, format 1 by the place's old key.
    fn opening_cipher(
        &self,
        header: &[u8; 64],
        key: &Key,
    ) -> Result<Box<dyn ChunkCipher>, PlaceError> {
        let sealing = PlaceError::Sealing;
        if let Some(id) = format_v2::key_id(header) {
            let keys = self.keys.as_ref().ok_or(sealing(SealFault::KeyUnknown))?;
            let file = keys.for_existing(&id)?;
            let format = FormatTwo::opening(header, &file, key).map_err(sealing)?;
            return Ok(Box::new(format));
        }
        if header.starts_with(MAGIC_V1) {
            let legacy = self.legacy.as_ref().ok_or(sealing(SealFault::WrongKey))?;
            let format = FormatOne::opening(header, legacy).map_err(sealing)?;
            return Ok(Box::new(format));
        }
        Err(sealing(SealFault::NotSealed))
    }

    /// A sealing stream of `source` for a new file at `key`, in format 2.
    fn sealing_reader<'a>(
        &self,
        key: &Key,
        source: &'a mut dyn Read,
    ) -> Result<SealingReader<'a>, PlaceError> {
        let keys = self
            .keys
            .as_ref()
            .ok_or(PlaceError::Sealing(SealFault::NoDataKeys))?;
        let file = keys.for_new(key)?;
        let (header, format) = FormatTwo::sealing(&file, key).map_err(PlaceError::Sealing)?;
        Ok(SealingReader::new(source, header, Box::new(format)))
    }

    /// After the inner place answered: the receipt in plain terms, or the existing object's
    /// plain hash compared with the offered one.
    fn settle(
        &self,
        key: &Key,
        answer: Result<Receipt, PlaceError>,
        offered: Option<(u64, Sha256Bytes)>,
    ) -> Result<Receipt, PlaceError> {
        let offered = match (&answer, offered) {
            (Err(_error), None) => return answer,
            (Ok(_receipt), None) => return Err(PlaceError::Internal("plain hash not finished")),
            (_answer, Some(offered)) => offered,
        };
        match answer {
            Err(PlaceError::Exists { key, .. }) => {
                let (_size, existing) = self.plain_digest(&key)?;
                Err(PlaceError::Exists {
                    same_bytes: existing == offered.1,
                    key,
                })
            }
            Err(error) => Err(error),
            Ok(receipt) => self.read_back(key, receipt, offered),
        }
    }

    fn read_back(
        &self,
        key: &Key,
        receipt: Receipt,
        offered: (u64, Sha256Bytes),
    ) -> Result<Receipt, PlaceError> {
        let (size, sha256) = self.plain_digest(key)?;
        if (size, sha256) != offered {
            return Err(PlaceError::ReadBackMismatch(key.clone()));
        }
        Ok(Receipt {
            size,
            sha256,
            sealed_sha256: Some(receipt.sha256),
            ..receipt
        })
    }
}

/// The place error for a failure while opening a sealed stream.
fn opening_error(error: std::io::Error) -> PlaceError {
    match stream::fault_of(&error) {
        Some(fault) => PlaceError::Sealing(fault),
        None => PlaceError::Io {
            operation: "open sealed object",
            error,
        },
    }
}

fn plain(size: u64) -> Result<u64, PlaceError> {
    plain_size(size).ok_or(PlaceError::Sealing(SealFault::Truncated))
}

impl<P: Place> Place for SealedPlace<P> {
    fn id(&self) -> PlaceId {
        self.inner.id()
    }

    fn now(&self) -> Mono {
        self.inner.now()
    }

    fn put_new(&self, key: &Key, source: &mut dyn Read) -> Result<Receipt, PlaceError> {
        let mut sealing = self.sealing_reader(key, source)?;
        let answer = self.inner.put_new(key, &mut sealing);
        let offered = sealing.plain();
        self.settle(key, answer, offered)
    }

    fn get(&self, key: &Key) -> Result<Box<dyn Read + Send>, PlaceError> {
        Ok(Box::new(self.open_reader(key)?))
    }

    fn head(&self, key: &Key) -> Result<Head, PlaceError> {
        let head = self.inner.head(key)?;
        Ok(Head {
            size: plain(head.size)?,
        })
    }

    fn list(
        &self,
        prefix: &Prefix,
        visit: &mut dyn FnMut(Listed) -> ControlFlow<()>,
    ) -> Result<ListEnd, PlaceError> {
        self.inner.list(prefix, &mut |listed| {
            let size = plain_size(listed.size).unwrap_or(0);
            visit(Listed {
                key: listed.key,
                size,
            })
        })
    }

    fn hold(&self, key: &Key, duration: Duration) -> Result<HoldTicket, PlaceError> {
        self.inner.hold(key, duration)
    }

    fn hold_status(&self, ticket: &HoldTicket) -> Result<HoldStatus, PlaceError> {
        self.inner.hold_status(ticket)
    }

    fn remove(&self, key: &Key, before: Mono) -> Result<Removed, PlaceError> {
        self.inner.remove(key, before)
    }

    /// A view of sealed bytes would be useless to a person: refused, never decrypted into one.
    fn clone_to(&self, _key: &Key, _destination: &Path) -> Result<Cloned, PlaceError> {
        Err(PlaceError::CloneRefused {
            reason: CloneRefusal::NotByThisPlace,
            os_code: None,
        })
    }

    fn probe(&self) -> Result<Capabilities, PlaceError> {
        self.inner.probe()
    }
}

#[cfg(test)]
#[allow(
    clippy::as_conversions,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::cognitive_complexity
)]
mod tests;
