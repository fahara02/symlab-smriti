//! S3-compatible places in the engine: a bucket, or a folder of one, that holds sealed copies
//! only. What a configuration names, the checks made before anything is sent, and the place
//! opened under its seal. The keys to sign with are read at opening from environment
//! variables whose names the configuration gives; the keys themselves are never configured.

use std::fmt;
use std::fs;
use std::net::IpAddr;

use smriti_layout::native;
use smriti_store::{Credentials, PlaceError, Prefix, S3Config, S3Place, S3Setup};

use crate::config::PlaceSpec;
use crate::error::EngineError;
use crate::ids::store_place;

/// The region signed for when a configuration names none.
const REGION_DEFAULT: &str = "us-east-1";
/// The shortest and longest bucket names an S3-compatible store accepts.
const BUCKET_BYTES: std::ops::RangeInclusive<usize> = 3..=63;

/// Where an S3-compatible place is and how to sign for it: the names of the environment
/// variables that hold the keys, never the keys.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct S3Spec {
    /// `http://host:port` of the store, or of a TLS terminator, on this host.
    pub endpoint: String,
    /// The region signed for.
    pub region: String,
    /// The bucket, which must exist.
    pub bucket: String,
    /// A folder inside the bucket that is the place's root; empty for the whole bucket.
    pub prefix: String,
    /// The name of the environment variable holding the access key.
    pub access_key_env: String,
    /// The name of the environment variable holding the secret key.
    pub secret_key_env: String,
    /// Path-style requests (`/bucket/key`), the only style built in.
    pub path_style: bool,
}

impl S3Spec {
    /// A place on `bucket` at `endpoint`, the whole bucket, region `us-east-1`, path-style,
    /// signed with the keys in the environment variables named.
    pub fn new(endpoint: &str, bucket: &str, access_key_env: &str, secret_key_env: &str) -> Self {
        S3Spec {
            endpoint: endpoint.to_owned(),
            region: REGION_DEFAULT.to_owned(),
            bucket: bucket.to_owned(),
            prefix: String::new(),
            access_key_env: access_key_env.to_owned(),
            secret_key_env: secret_key_env.to_owned(),
            path_style: true,
        }
    }

    /// The same place with the region signed for.
    #[must_use]
    pub fn with_region(mut self, region: &str) -> S3Spec {
        region.clone_into(&mut self.region);
        self
    }

    /// The same place in a folder of the bucket.
    #[must_use]
    pub fn with_prefix(mut self, prefix: &str) -> S3Spec {
        prefix.clone_into(&mut self.prefix);
        self
    }

    /// Checks what can be checked without sending anything or reading the environment.
    pub fn check(&self) -> Result<(), S3Refusal> {
        if !self.path_style {
            return Err(S3Refusal::VirtualHostedNotBuiltIn);
        }
        check_endpoint(&self.endpoint)?;
        if !bucket_fits(&self.bucket) {
            return Err(S3Refusal::BadBucket);
        }
        if self.root().is_none() {
            return Err(S3Refusal::BadPrefix);
        }
        let region_fits = !self.region.is_empty()
            && self
                .region
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-');
        if !region_fits {
            return Err(S3Refusal::BadRegion);
        }
        for name in [&self.access_key_env, &self.secret_key_env] {
            if !variable_name_fits(name) {
                return Err(S3Refusal::BadVariableName(name.clone()));
            }
        }
        Ok(())
    }

    /// The place's root inside the bucket; none for a prefix that is not a key prefix.
    fn root(&self) -> Option<Prefix> {
        if self.prefix.is_empty() {
            Some(Prefix::root())
        } else {
            Prefix::new(&self.prefix).ok()
        }
    }

    /// The store's configuration, with the keys read from the environment now.
    fn config(&self) -> Result<S3Config, S3Refusal> {
        let read = |name: &String| {
            std::env::var(name).map_err(|_absent| S3Refusal::CredentialMissing(name.clone()))
        };
        let credentials = Credentials {
            access_key: read(&self.access_key_env)?,
            secret_key: read(&self.secret_key_env)?,
        };
        Ok(S3Config {
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            root: self.root().ok_or(S3Refusal::BadPrefix)?,
            credentials,
        })
    }
}

/// Why an S3-compatible place is refused, at configuration load or at opening, before
/// anything is sent to the store.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum S3Refusal {
    /// Not sealed (`sealed = true`, or an old `seal_key` with its `seal_escrow`): an S3 place
    /// holds ciphertext only.
    NotSealed,
    /// An S3 place cannot be a removable volume.
    Removable,
    /// `https://`: the place speaks `http://` only; run a TLS terminator on this host and name
    /// it instead.
    HttpsNotBuiltIn,
    /// `http://` to another host: copies and signatures would cross the network without TLS.
    PlainHttpOffHost,
    /// Not `http://host[:port]` (a user name in it included).
    BadEndpoint,
    /// `path_style = false`: virtual-hosted requests are not built in.
    VirtualHostedNotBuiltIn,
    /// Not a bucket name: 3 to 63 lowercase letters, digits, `-` and `.`.
    BadBucket,
    /// The prefix is not a key prefix (no empty, `.` or `..` parts, no `.smriti`).
    BadPrefix,
    /// The region is empty or holds other than letters, digits and `-`.
    BadRegion,
    /// Not an environment variable's name (`[A-Z_][A-Z0-9_]*`): perhaps a key written where
    /// its variable's name belongs.
    BadVariableName(String),
    /// The environment variable named is not set at opening.
    CredentialMissing(String),
}

impl S3Refusal {
    /// The refusal's stable snake-case name.
    pub fn code(&self) -> &'static str {
        match self {
            S3Refusal::NotSealed => "s3_not_sealed",
            S3Refusal::Removable => "s3_removable",
            S3Refusal::HttpsNotBuiltIn => "s3_https_not_built_in",
            S3Refusal::PlainHttpOffHost => "s3_plain_http_off_host",
            S3Refusal::BadEndpoint => "s3_bad_endpoint",
            S3Refusal::VirtualHostedNotBuiltIn => "s3_virtual_hosted_not_built_in",
            S3Refusal::BadBucket => "s3_bad_bucket",
            S3Refusal::BadPrefix => "s3_bad_prefix",
            S3Refusal::BadRegion => "s3_bad_region",
            S3Refusal::BadVariableName(_) => "s3_bad_variable_name",
            S3Refusal::CredentialMissing(_) => "s3_credential_missing",
        }
    }
}

impl fmt::Display for S3Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = self.code();
        match self {
            S3Refusal::NotSealed => write!(
                formatter,
                "{code}: an s3 place holds ciphertext only; seal it (sealed = true)"
            ),
            S3Refusal::HttpsNotBuiltIn => write!(
                formatter,
                "{code}: run a TLS terminator on this host and name its http://localhost address"
            ),
            S3Refusal::PlainHttpOffHost => write!(
                formatter,
                "{code}: http:// is allowed to this host only; reach a remote store through TLS"
            ),
            S3Refusal::BadVariableName(name) | S3Refusal::CredentialMissing(name) => {
                write!(formatter, "{code}: variable {name:?}")
            }
            S3Refusal::Removable
            | S3Refusal::BadEndpoint
            | S3Refusal::VirtualHostedNotBuiltIn
            | S3Refusal::BadBucket
            | S3Refusal::BadPrefix
            | S3Refusal::BadRegion => formatter.write_str(code),
        }
    }
}

/// The S3 rules for one place: none for a place without `s3`; an S3 place must be sealed (by
/// the home's data keys, or by an old key with its escrow named), and not removable.
pub(crate) fn check_place(spec: &PlaceSpec) -> Result<(), S3Refusal> {
    let Some(s3) = &spec.s3 else {
        return Ok(());
    };
    if spec.volume.is_some() {
        return Err(S3Refusal::Removable);
    }
    let old_seal = spec.seal_key.is_some() && spec.seal_escrow.is_some();
    if spec.tenant_keys.is_none() && !old_seal {
        return Err(S3Refusal::NotSealed);
    }
    s3.check()
}

/// Opens the S3 place `spec` names, its spool in `spec.root`. With `make`, a bucket folder
/// that is not a place yet is made one with the configured id, the id is checked, and the
/// native layout's declarations are laid down (in clear: they say nothing of any object).
pub(crate) fn open(
    spec: &PlaceSpec,
    s3: &S3Spec,
    instance: u64,
    make: bool,
) -> Result<S3Place, EngineError> {
    let refused = |refusal| EngineError::S3 {
        place: spec.id,
        refusal,
    };
    let place_error = |error| EngineError::Place {
        place: spec.id,
        error,
    };
    check_place(spec).map_err(refused)?;
    let config = s3.config().map_err(refused)?;
    fs::create_dir_all(&spec.root).map_err(EngineError::home("create s3 spool folder"))?;
    let setup = S3Setup::new(instance, spec.root.clone());
    let place = match S3Place::open(&config, setup.clone()) {
        Err(PlaceError::NotAPlace) if make => S3Place::create(&config, store_place(spec.id), setup),
        other => other,
    }
    .map_err(place_error)?;
    if make {
        made_ready(spec, &place)?;
    }
    Ok(place)
}

/// Checks the id written on the place and lays down the native layout's declarations.
fn made_ready(spec: &PlaceSpec, place: &S3Place) -> Result<(), EngineError> {
    let found = smriti_store::Place::id(place);
    if found != store_place(spec.id) {
        return Err(EngineError::WrongPlace {
            expected: spec.id,
            found,
        });
    }
    native::init(place).map_err(EngineError::Layout)
}

/// Every check of the endpoint that needs no connection.
fn check_endpoint(endpoint: &str) -> Result<(), S3Refusal> {
    if endpoint.starts_with("https://") {
        return Err(S3Refusal::HttpsNotBuiltIn);
    }
    let rest = endpoint
        .strip_prefix("http://")
        .ok_or(S3Refusal::BadEndpoint)?;
    let authority = rest.split('/').next().unwrap_or_default();
    if authority.contains('@') || authority.is_empty() {
        return Err(S3Refusal::BadEndpoint);
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        Some(_) => return Err(S3Refusal::BadEndpoint),
        None => authority,
    };
    if is_loopback(host) {
        Ok(())
    } else {
        Err(S3Refusal::PlainHttpOffHost)
    }
}

/// True for `localhost` and loopback addresses.
fn is_loopback(host: &str) -> bool {
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    bare.eq_ignore_ascii_case("localhost")
        || bare
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

/// True for a bucket name an S3-compatible store accepts.
fn bucket_fits(bucket: &str) -> bool {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.';
    let ends = |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    BUCKET_BYTES.contains(&bucket.len())
        && bucket.chars().all(allowed)
        && ends(bucket.chars().next())
        && ends(bucket.chars().last())
}

/// True for an environment variable's name: `[A-Z_][A-Z0-9_]*`.
fn variable_name_fits(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(endpoint: &str) -> S3Spec {
        S3Spec::new(endpoint, "archive-1", "ACCESS_VAR", "SECRET_VAR")
    }

    // covers: REQ-ENGINE-019
    #[test]
    fn endpoints_buckets_and_variable_names_are_checked_before_anything_is_sent() {
        let cases = [
            ("http://127.0.0.1:9000", Ok(())),
            ("http://localhost:9000/base", Ok(())),
            ("http://[::1]:9000", Ok(())),
            ("https://store.example.net", Err(S3Refusal::HttpsNotBuiltIn)),
            (
                "http://store.example.net:9000",
                Err(S3Refusal::PlainHttpOffHost),
            ),
            ("http://192.0.2.10", Err(S3Refusal::PlainHttpOffHost)),
            ("ftp://localhost", Err(S3Refusal::BadEndpoint)),
            ("http://user@localhost:9000", Err(S3Refusal::BadEndpoint)),
            ("http://localhost:port", Err(S3Refusal::BadEndpoint)),
        ];
        for (endpoint, expected) in cases {
            assert_eq!(spec(endpoint).check(), expected, "{endpoint}");
        }
        let local = spec("http://localhost:9000");
        let mut bad = local.clone();
        bad.bucket = "Bad_Bucket".to_owned();
        let mut pasted = local.clone();
        pasted.secret_key_env = "invented/Secret+Value".to_owned();
        let mut hosted = local.clone();
        hosted.path_style = false;
        let named = S3Refusal::BadVariableName(pasted.secret_key_env.clone());
        let fields = [
            (bad, S3Refusal::BadBucket),
            (local.clone().with_prefix("a/../b"), S3Refusal::BadPrefix),
            (local.with_region(""), S3Refusal::BadRegion),
            (pasted, named),
            (hosted, S3Refusal::VirtualHostedNotBuiltIn),
        ];
        for (spec, expected) in fields {
            assert_eq!(spec.check(), Err(expected));
        }
    }
}
