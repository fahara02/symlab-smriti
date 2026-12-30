//! The `[place.s3]` table of a `[[place]]` with `kind = "s3"`: an S3-compatible bucket that
//! holds the place's copies, sealed. The keys to sign with are named by environment variable,
//! never written in the file; an S3 place that is not sealed (`sealed = true`, or an old
//! `seal_key` with its `seal_escrow`) is refused here, at load, before anything could be sent.

use serde::Deserialize;
use smriti_engine::{PlaceSpec, S3Spec};

/// The kind of a place in the file.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PlaceKind {
    /// A folder (or a removable volume's folder): the default.
    #[default]
    Folder,
    /// An S3-compatible bucket; `root` is then the local spool folder.
    S3,
}

/// `[place.s3]`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3Section {
    /// `http://host:port` on this host: the store, or a TLS terminator in front of it.
    endpoint: String,
    /// The bucket, which must exist.
    bucket: String,
    /// A folder inside the bucket; the whole bucket when absent.
    prefix: Option<String>,
    /// The region signed for (default `us-east-1`).
    region: Option<String>,
    /// The name of the environment variable holding the access key.
    access_key_env: String,
    /// The name of the environment variable holding the secret key.
    secret_key_env: String,
    /// Path-style requests; only `true` is built in.
    #[serde(default = "yes")]
    path_style: bool,
}

/// The default of `path_style`.
fn yes() -> bool {
    true
}

/// The spec of place `name` with its S3 table applied, checked by the engine's S3 rules; a
/// kind and a table that do not go together are refused.
pub fn apply(
    name: &str,
    kind: PlaceKind,
    section: Option<&S3Section>,
    spec: PlaceSpec,
) -> Result<PlaceSpec, String> {
    let spec = match (kind, section) {
        (PlaceKind::Folder, None) => return Ok(spec),
        (PlaceKind::Folder, Some(_)) => {
            return Err(format!(
                "place {name:?}: an [place.s3] table needs kind = \"s3\""
            ));
        }
        (PlaceKind::S3, None) => {
            return Err(format!(
                "place {name:?}: kind = \"s3\" needs a [place.s3] table"
            ));
        }
        (PlaceKind::S3, Some(section)) => spec.with_s3(spec_of(section)),
    };
    spec.check_s3()
        .map_err(|refusal| format!("place {name:?}: {refusal}"))?;
    Ok(spec)
}

/// The engine's S3 spec from the table.
fn spec_of(section: &S3Section) -> S3Spec {
    let mut s3 = S3Spec::new(
        &section.endpoint,
        &section.bucket,
        &section.access_key_env,
        &section.secret_key_env,
    );
    if let Some(region) = &section.region {
        s3 = s3.with_region(region);
    }
    if let Some(prefix) = &section.prefix {
        s3 = s3.with_prefix(prefix);
    }
    s3.path_style = section.path_style;
    s3
}
