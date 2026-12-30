//! Data keys: one random 256-bit key per object, and one for the archive's own bookkeeping,
//! each wrapped by AES Key Wrap (RFC 3394) under its tenant's key-encryption key (a
//! [`SealKey`]). A place never holds a data key, wrapped or not: a sealed file names its data
//! key by a random id, and the host gives the key back through [`FileKeys`]. So destroying a
//! data key in the host's home reaches every copy, those that cannot be reached included.

use std::sync::Arc;

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, Payload};
use aes_kw::KwAes256;
use aes_kw::cipher::KeyInit;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

use super::key::SealKey;
use crate::error::{PlaceError, SealFault};
use crate::ids::to_hex;
use crate::key::Key;

/// Bytes of a data key's id.
pub const DATA_KEY_ID_BYTES: usize = 16;
/// Bytes of a data key wrapped by AES-KW: the key and the 8-byte integrity block.
pub const WRAPPED_KEY_BYTES: usize = 40;

/// A 256-bit data key, wiped from memory when dropped and never printed.
#[derive(Clone)]
pub struct DataKey(Zeroizing<[u8; 32]>);

impl std::fmt::Debug for DataKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("DataKey(hidden)")
    }
}

impl DataKey {
    /// A new data key from the system's random source.
    pub fn random() -> Result<DataKey, PlaceError> {
        let mut bytes = Zeroizing::new([0_u8; 32]);
        getrandom::fill(&mut *bytes)
            .map_err(|_error| PlaceError::Sealing(SealFault::NoRandomness))?;
        Ok(DataKey(bytes))
    }

    /// The key's bytes.
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// The id of a data key: random, written in every file it seals, never derived from the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DataKeyId(pub [u8; DATA_KEY_ID_BYTES]);

impl DataKeyId {
    /// A new id from the system's random source.
    pub fn random() -> Result<DataKeyId, PlaceError> {
        let mut bytes = [0_u8; DATA_KEY_ID_BYTES];
        getrandom::fill(&mut bytes)
            .map_err(|_error| PlaceError::Sealing(SealFault::NoRandomness))?;
        Ok(DataKeyId(bytes))
    }

    /// The id in lowercase hexadecimal.
    pub fn as_hex(&self) -> String {
        to_hex(&self.0)
    }
}

/// Whose a sealed file is: an object's (its plain SHA-256), or the archive's own bookkeeping.
/// It is bound into every chunk, so a file is never opened as another object's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// The object with this plain SHA-256.
    Object([u8; 32]),
    /// The archive: journal records, decisions, declarations and the other bookkeeping.
    Archive,
}

impl Owner {
    /// The 32 bytes bound into each chunk: the object's id, or zeros for the archive.
    pub(crate) fn bytes(&self) -> [u8; 32] {
        match self {
            Owner::Object(id) => *id,
            Owner::Archive => [0; 32],
        }
    }
}

/// What seals or opens one file: its data key, the key's id, and whose the file is.
#[derive(Clone, Debug)]
pub struct FileKey {
    /// The data key's id, written in the file's header.
    pub id: DataKeyId,
    /// The data key.
    pub key: DataKey,
    /// Whose the file is.
    pub owner: Owner,
}

/// The host's data keys, as a sealed place asks for them. The host keeps them wrapped by its
/// tenants' keys, outside every place.
pub trait FileKeys: Send + Sync {
    /// The data key that seals a new file at `key`: the object's own for an object's files,
    /// the archive's for bookkeeping. Refused with [`SealFault::EscrowMissing`] when the
    /// tenant's key has no confirmed escrow, [`SealFault::KeyDestroyed`] when it was shredded.
    fn for_new(&self, key: &Key) -> Result<FileKey, PlaceError>;

    /// The data key named `id` in a sealed file's header: [`SealFault::KeyUnknown`] when the
    /// home has none of that id, [`SealFault::KeyDestroyed`] when it was destroyed.
    fn for_existing(&self, id: &DataKeyId) -> Result<FileKey, PlaceError>;
}

/// Wraps `key` under the key-encryption key `kek` by AES-KW (RFC 3394).
pub fn wrap_data_key(kek: &SealKey, key: &DataKey) -> Result<[u8; WRAPPED_KEY_BYTES], PlaceError> {
    let wrapper = KwAes256::new(&(*kek.bytes()).into());
    let mut out = [0_u8; WRAPPED_KEY_BYTES];
    let _wrapped = wrapper
        .wrap_key(key.bytes(), &mut out)
        .map_err(|_error| PlaceError::Internal("a data key did not wrap"))?;
    Ok(out)
}

/// Unwraps a data key wrapped under `kek`; [`SealFault::WrongKey`] when the integrity check of
/// AES-KW fails (another key-encryption key, or changed bytes).
pub fn unwrap_data_key(
    kek: &SealKey,
    wrapped: &[u8; WRAPPED_KEY_BYTES],
) -> Result<DataKey, PlaceError> {
    let wrapper = KwAes256::new(&(*kek.bytes()).into());
    let mut out = Zeroizing::new([0_u8; 32]);
    let _unwrapped = wrapper
        .unwrap_key(wrapped, &mut *out)
        .map_err(|_error| PlaceError::Sealing(SealFault::WrongKey))?;
    Ok(DataKey(out))
}

/// The AES-256-GCM cipher sealing the description of a data key kept beside its wrapped form
/// under the KEK `kek`: HKDF-SHA256 of the data key, bound to the KEK.
fn description_cipher(key: &DataKey, kek: &[u8; 8]) -> Result<Aes256Gcm, PlaceError> {
    let derive = Hkdf::<Sha256>::new(None, key.bytes());
    let mut info = b"smriti-key-shelf description\n".to_vec();
    info.extend_from_slice(kek);
    let mut okm = Zeroizing::new([0_u8; 32]);
    derive
        .expand(&info, &mut *okm)
        .map_err(|_error| PlaceError::Internal("a description key did not derive"))?;
    Ok(Aes256Gcm::new(&(*okm).into()))
}

/// `text` (whose a data key is, its tenant, when it was made) sealed under the data key itself,
/// so a copy of a wrapped key kept at a place tells nothing until its KEK unwraps it. Each
/// description key seals one text only, so the zero nonce is never reused for another.
pub fn seal_description(key: &DataKey, kek: &[u8; 8], text: &[u8]) -> Result<Vec<u8>, PlaceError> {
    let payload = Payload {
        msg: text,
        aad: kek,
    };
    description_cipher(key, kek)?
        .encrypt(&[0_u8; 12].into(), payload)
        .map_err(|_error| PlaceError::Internal("a description did not seal"))
}

/// The text sealed by [`seal_description`]; [`SealFault::Tampered`] when it does not open.
pub fn open_description(
    key: &DataKey,
    kek: &[u8; 8],
    sealed: &[u8],
) -> Result<Vec<u8>, PlaceError> {
    let payload = Payload {
        msg: sealed,
        aad: kek,
    };
    description_cipher(key, kek)?
        .decrypt(&[0_u8; 12].into(), payload)
        .map_err(|_error| PlaceError::Sealing(SealFault::Tampered))
}

/// One data key, held in memory, for every file: for the contract suite and tests, never for
/// an archive (its key dies with the process).
#[derive(Clone, Debug)]
pub struct MemoryKeys {
    key: FileKey,
}

impl MemoryKeys {
    /// A new random data key.
    pub fn new() -> Result<Arc<MemoryKeys>, PlaceError> {
        let key = FileKey {
            id: DataKeyId::random()?,
            key: DataKey::random()?,
            owner: Owner::Archive,
        };
        Ok(Arc::new(MemoryKeys { key }))
    }
}

impl FileKeys for MemoryKeys {
    fn for_new(&self, _key: &Key) -> Result<FileKey, PlaceError> {
        Ok(self.key.clone())
    }

    fn for_existing(&self, id: &DataKeyId) -> Result<FileKey, PlaceError> {
        if *id == self.key.id {
            Ok(self.key.clone())
        } else {
            Err(PlaceError::Sealing(SealFault::KeyUnknown))
        }
    }
}

#[cfg(test)]
#[allow(clippy::cognitive_complexity)]
mod tests {
    use super::*;

    // covers: REQ-SEAL-008
    #[test]
    fn a_wrapped_key_unwraps_only_under_its_own_kek() {
        // RFC 3394, 4.6: 256 bits of key data wrapped with a 256-bit KEK.
        let mut kek = [0_u8; 32];
        for (slot, byte) in kek.iter_mut().zip(0_u8..) {
            *slot = byte;
        }
        let kek = SealKey::from_bytes(kek);
        let mut data = [0_u8; 32];
        for (slot, byte) in data
            .iter_mut()
            .zip((0_u8..16).map(|n| n.wrapping_mul(0x11)))
        {
            *slot = byte;
        }
        for (slot, byte) in data.iter_mut().skip(16).zip(0_u8..) {
            *slot = byte;
        }
        let key = DataKey(Zeroizing::new(data));
        let wrapped = wrap_data_key(&kek, &key).unwrap();
        let expected = "28c9f404c4b810f4cbccb35cfb87f8263f5786e2d80ed326\
                        cbc7f0e71a99f43bfb988b9b7a02dd21";
        assert_eq!(to_hex(&wrapped), expected);
        assert_eq!(unwrap_data_key(&kek, &wrapped).unwrap().bytes(), &data);
        let other = SealKey::from_bytes([9; 32]);
        assert!(matches!(
            unwrap_data_key(&other, &wrapped),
            Err(PlaceError::Sealing(SealFault::WrongKey))
        ));
        let mut changed = wrapped;
        changed[5] ^= 1;
        assert!(unwrap_data_key(&kek, &changed).is_err());
        assert!(!format!("{key:?}").contains("11"));
        let sealed = seal_description(&key, &[3; 8], b"tenant office").unwrap();
        assert_eq!(
            open_description(&key, &[3; 8], &sealed).unwrap(),
            b"tenant office"
        );
        assert!(
            open_description(&key, &[4; 8], &sealed).is_err(),
            "bound to its KEK"
        );
    }
}
