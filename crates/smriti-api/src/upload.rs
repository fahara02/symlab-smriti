//! `POST /v1/offer/upload`: an object's bytes in the request itself, for a host that keeps no file
//! the daemon can read (sound forwarded by a speech hub, say). The bytes are written to the home's
//! `intake` folder under their own SHA-256 (written, synced, then renamed into place) and offered
//! from there like any other file; the answer is the offer's, a receipt only when its outcome is
//! `accepted` or `already_accepted`. The `Smriti-Sha256` header, when sent, must be the bytes'
//! hash; `Smriti-Labels` (a JSON object), `Smriti-Origin` and `Smriti-Names` (a JSON list) go
//! with the offer.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;

use serde_json::Value;

use crate::error::{ApiError, Code};
use crate::http::{Request, Response};
use crate::routes::{command_response, error_response};
use crate::worker::{Command, Msg, Shared};

/// The path of uploads.
pub const UPLOAD_PATH: &str = "/v1/offer/upload";
/// The most bytes of one upload.
pub const UPLOAD_BYTES_MAX: u64 = 64 * 1_048_576;

/// The home's intake folder, where uploaded objects wait to be offered.
pub fn intake_folder(home: &Path) -> PathBuf {
    home.join("intake")
}

/// The answer to an upload.
pub(crate) fn response(shared: &Arc<Shared>, sender: &Sender<Msg>, request: &Request) -> Response {
    if !shared.token.admits(request.header("authorization")) {
        return error_response(&ApiError::new(Code::Unauthorized, "token missing or wrong"));
    }
    if request.method != "POST" {
        return error_response(&ApiError::new(Code::NotFound, "uploads are POST"));
    }
    match offered_request(shared, request) {
        Ok((offered, path)) => {
            let answer = command_response(shared, sender, &offered, Command::Offer);
            if answer.status == 200 {
                // Kept at its places now (or refused, and the host sends it again): the waiting
                // copy goes.
                let _gone = fs::remove_file(&path);
            }
            answer
        }
        Err(error) => error_response(&error),
    }
}

/// Writes the bytes to the intake folder and makes the offer's request for them.
fn offered_request(
    shared: &Arc<Shared>,
    request: &Request,
) -> Result<(Request, PathBuf), ApiError> {
    if request.body.is_empty() {
        return Err(ApiError::field("body", "the object's bytes"));
    }
    let digest = crate::ids::hex(&smriti_store::sha256_bytes(&request.body));
    if let Some(given) = request.header("smriti-sha256")
        && !given.eq_ignore_ascii_case(&digest)
    {
        return Err(ApiError::new(
            Code::DigestMismatch,
            "the bytes' SHA-256 is not the one given",
        ));
    }
    let folder = intake_folder(&shared.config.engine.home);
    let path = folder.join(format!("{digest}.upload"));
    if !path.exists() {
        write_synced(&folder, &path, &request.body).map_err(|error| {
            ApiError::new(Code::Unavailable, format!("the intake folder: {error}"))
        })?;
    }
    let body = offer_body(request, &path, digest)?;
    let mut offered = request.clone();
    offered.path = "/v1/offer".to_owned();
    offered.body = serde_json::to_vec(&body).unwrap_or_default();
    Ok((offered, path))
}

/// The offer's JSON body: the waiting file, its hash, and the labels, names and origin sent.
fn offer_body(
    request: &Request,
    path: &Path,
    digest: String,
) -> Result<serde_json::Map<String, Value>, ApiError> {
    let json_header = |name: &str| -> Result<Option<Value>, ApiError> {
        request
            .header(name)
            .map(|text| serde_json::from_str(text).map_err(|_| ApiError::field(name, "JSON")))
            .transpose()
    };
    let mut body = serde_json::Map::new();
    let _path = body.insert(
        "path".to_owned(),
        Value::from(path.to_string_lossy().into_owned()),
    );
    let _sha = body.insert("sha256".to_owned(), Value::from(digest));
    if let Some(labels) = json_header("smriti-labels")? {
        let _labels = body.insert("labels".to_owned(), labels);
    }
    if let Some(names) = json_header("smriti-names")? {
        let _names = body.insert("names".to_owned(), names);
    }
    if let Some(origin) = request.header("smriti-origin") {
        let _origin = body.insert("origin".to_owned(), Value::from(origin));
    }
    Ok(body)
}

/// Writes a file under a temporary name, syncs it, then renames it into place.
fn write_synced(folder: &Path, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(folder)?;
    let temporary = path.with_extension("part");
    let mut file = File::create(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}
