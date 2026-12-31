//! Removal certificates: signed with ed25519 by a key the host gives in a file, verified offline
//! by a function anyone can call (a command-line tool included) with the certificate's bytes
//! alone. The key file is refused when it lies inside a place: the key never travels with the
//! copies it vouches for. The signature covers the certificate body's canonical bytes after a
//! fixed domain, so an edit of any field, or of the key, fails verification.

use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use smriti_core::{
    CalendarMs, CertificateBody, Command, DecodeError, GovernanceFact, SignedCertificate,
    finished_removal,
};

use crate::engine::Engine;
use crate::governance::GovernanceError;

/// Bytes of an ed25519 secret key.
const SEED_BYTES: usize = 32;

/// Why a key file could not be used.
#[derive(Debug)]
#[non_exhaustive]
pub enum KeyFileError {
    /// It could not be read.
    Unreadable(std::io::Error),
    /// It lies inside a place's folder: a key is never kept with the copies.
    OnPlace(PathBuf),
    /// It holds neither 32 raw bytes nor 64 hexadecimal digits.
    WrongForm,
}

/// Why a certificate does not verify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CertificateError {
    /// The bytes are not a certificate's canonical form.
    Unreadable(DecodeError),
    /// The public key is not a valid ed25519 key.
    BadKey,
    /// The signature does not match the body and the key.
    BadSignature,
    /// It verifies, but under another key than the one trusted.
    UntrustedKey,
}

/// The key that signs certificates. Its secret never leaves this value.
pub struct CertificateKey {
    signing: SigningKey,
}

impl std::fmt::Debug for CertificateKey {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "CertificateKey({:02x?})", self.public_key())
    }
}

impl CertificateKey {
    /// A key from its 32-byte secret, for hosts that keep keys elsewhere than in a file.
    #[must_use]
    pub fn from_seed(seed: [u8; SEED_BYTES]) -> CertificateKey {
        CertificateKey {
            signing: SigningKey::from_bytes(&seed),
        }
    }

    /// The public key, to give to whoever verifies.
    #[must_use]
    pub fn public_key(&self) -> [u8; 32] {
        self.signing.verifying_key().to_bytes()
    }

    /// Signs a certificate body.
    #[must_use]
    pub fn sign(&self, body: CertificateBody) -> SignedCertificate {
        let signature = self.signing.sign(&body.signing_bytes()).to_bytes();
        SignedCertificate {
            body,
            public_key: self.public_key(),
            signature,
        }
    }
}

/// Reads a key file: 32 raw bytes, or 64 hexadecimal digits with blanks around them.
fn read_seed(path: &Path) -> Result<[u8; SEED_BYTES], KeyFileError> {
    let bytes = fs::read(path).map_err(KeyFileError::Unreadable)?;
    if let Ok(seed) = <[u8; SEED_BYTES]>::try_from(bytes.as_slice()) {
        return Ok(seed);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| KeyFileError::WrongForm)?;
    let digits: Vec<u8> = text.trim().bytes().collect();
    let mut seed = [0_u8; SEED_BYTES];
    if digits.len() != SEED_BYTES.saturating_mul(2) {
        return Err(KeyFileError::WrongForm);
    }
    for (out, pair) in seed.iter_mut().zip(digits.as_chunks::<2>().0) {
        let pair = std::str::from_utf8(pair).map_err(|_| KeyFileError::WrongForm)?;
        *out = u8::from_str_radix(pair, 16).map_err(|_| KeyFileError::WrongForm)?;
    }
    Ok(seed)
}

/// Verifies a certificate offline: its signature over its body under its own key, and, when
/// `trusted` is given, that the key is that one.
///
/// # Errors
/// `BadKey`, `BadSignature` or `UntrustedKey`.
pub fn verify_certificate(
    certificate: &SignedCertificate,
    trusted: Option<&[u8; 32]>,
) -> Result<(), CertificateError> {
    let key =
        VerifyingKey::from_bytes(&certificate.public_key).map_err(|_| CertificateError::BadKey)?;
    let signature = Signature::from_bytes(&certificate.signature);
    key.verify_strict(&certificate.body.signing_bytes(), &signature)
        .map_err(|_| CertificateError::BadSignature)?;
    if trusted.is_some_and(|trusted| *trusted != certificate.public_key) {
        return Err(CertificateError::UntrustedKey);
    }
    Ok(())
}

/// Reads a certificate from its canonical bytes and verifies it, as `verify_certificate`.
///
/// # Errors
/// `Unreadable` for bytes that are not a certificate, or the errors of `verify_certificate`.
pub fn verify_certificate_bytes(
    bytes: &[u8],
    trusted: Option<&[u8; 32]>,
) -> Result<SignedCertificate, CertificateError> {
    let certificate = SignedCertificate::from_bytes(bytes).map_err(CertificateError::Unreadable)?;
    verify_certificate(&certificate, trusted)?;
    Ok(certificate)
}

impl Engine {
    /// Reads the key file at `path`, refusing one that lies inside any place's folder.
    pub fn load_certificate_key(&self, path: &Path) -> Result<CertificateKey, GovernanceError> {
        let key_path = fs::canonicalize(path)
            .map_err(|error| GovernanceError::KeyFile(KeyFileError::Unreadable(error)))?;
        for root in self.place_roots() {
            let inside = fs::canonicalize(&root).is_ok_and(|root| key_path.starts_with(root));
            if inside {
                return Err(GovernanceError::KeyFile(KeyFileError::OnPlace(root)));
            }
        }
        let seed = read_seed(&key_path).map_err(GovernanceError::KeyFile)?;
        Ok(CertificateKey::from_seed(seed))
    }

    /// Signs and journals the certificate of every authorized removal whose copies are all
    /// removed, then runs until idle. Each certificate is kept in the journal forever, and
    /// names the keys of the object destroyed before it was issued (crypto-shredding): the
    /// copies it lists as left are then left with their keys destroyed.
    pub fn issue_certificates(
        &mut self,
        key: &CertificateKey,
        today: CalendarMs,
    ) -> Result<Vec<SignedCertificate>, GovernanceError> {
        let head = self.core.archive.head();
        let mut issued = Vec::new();
        let objects: Vec<_> = self.core.index.objects().collect();
        for object in objects {
            let record = self
                .core
                .index
                .record(object)
                .map_err(GovernanceError::Index)?;
            let Some(mut body) = record.and_then(|record| finished_removal(&record, today, head))
            else {
                continue;
            };
            body.keys_destroyed = self.keys_destroyed(object)?;
            let certificate = key.sign(body);
            let fact = GovernanceFact::CertificateIssued {
                certificate: certificate.clone(),
            };
            self.must_take(&Command::Govern(fact))?;
            issued.push(certificate);
        }
        self.run_until_idle()?;
        Ok(issued)
    }
}
