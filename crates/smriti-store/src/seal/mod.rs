//! Sealing at a place: encryption per place, off unless a place is wrapped in a
//! [`SealedPlace`]. Every object is sealed on its own, in chunks, by XChaCha20-Poly1305. The
//! identity stays the SHA-256 of the plain bytes: receipts, listings and `head` speak of the
//! plain file, and the read-back after writing opens the sealed object and compares the plain
//! hash. The key comes from a host-given file that must not lie inside the place.

mod escrow;
mod key;
mod stream;

use std::io::Read;
use std::ops::ControlFlow;
use std::path::Path;
use std::time::Duration;

use crate::digest;
use crate::error::{CloneRefusal, PlaceError, SealFault};
use crate::ids::{Mono, PlaceId, Sha256Bytes};
use crate::key::{Key, Prefix};
use crate::place::{
    Capabilities, Cloned, Head, HoldStatus, HoldTicket, ListEnd, Listed, Place, Receipt, Removed,
};

pub use escrow::{
    ESCROW_FILE_HEADER, EscrowCost, PASSPHRASE_BYTES_MIN, Passphrase, check_escrow, escrow_key_id,
    open_escrow, restore_key_file, write_escrow, write_escrow_with,
};
pub use key::{KEY_FILE_HEADER, PlaceLocation, SealKey, write_key_file, write_new_key_file};
pub use stream::{CHUNK_BYTES, OpeningReader, SealingReader, plain_size};

/// Bytes hashed at a time while opening.
const HASH_BUFFER_BYTES: u32 = 65_536;

/// A place whose objects are sealed before they reach it.
pub struct SealedPlace<P: Place> {
    inner: P,
    key: SealKey,
}

impl<P: Place> SealedPlace<P> {
    /// Seals everything written to `inner` with `key`.
    pub fn new(inner: P, key: SealKey) -> SealedPlace<P> {
        SealedPlace { inner, key }
    }

    /// The id of the key that seals this place.
    pub fn key_id(&self) -> [u8; 8] {
        self.key.id()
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
        let sealed = self.inner.get(key)?;
        OpeningReader::new(sealed, &self.key).map_err(opening_error)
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
        let mut sealing = SealingReader::new(source, &self.key).map_err(PlaceError::Sealing)?;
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
