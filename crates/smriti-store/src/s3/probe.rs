//! What an S3-compatible store can do, measured: whether it refuses a second create of a name
//! (without that it could replace an original, and is refused as a place), whether the bucket
//! has object lock, and whether it keeps versions. And the bucket's creation, for setting up.

use std::sync::Arc;
use std::time::Instant;

use super::request::{Call, Client, status_error, success, success_text};
use super::{S3Config, S3Place};
use crate::error::{PlaceError, RemoteFault, StoreCode};
use crate::place::{Capabilities, Capability, FsyncCost};
use crate::remote::http::Endpoint;
use crate::remote::wall::WallClock;
use crate::remote::xml;

/// What a store's bucket can do, measured just now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreCapabilities {
    /// A second `PUT` with `If-None-Match: *` is refused (412).
    pub conditional_create: Capability,
    /// The bucket has object lock enabled (retention and legal holds can be set).
    pub object_lock: Capability,
    /// The bucket keeps versions.
    pub versioning: Capability,
}

impl S3Place {
    /// Measures conditional create, object lock and versioning.
    pub fn probe_store(&self) -> Result<StoreCapabilities, PlaceError> {
        Ok(StoreCapabilities {
            conditional_create: self.probe_conditional_create()?,
            object_lock: self.probe_object_lock()?,
            versioning: self.probe_versioning()?,
        })
    }

    /// Refuses a store that does not refuse a second create.
    pub(super) fn require_conditional_create(&self) -> Result<(), PlaceError> {
        match self.probe_conditional_create()? {
            Capability::Yes => Ok(()),
            Capability::No | Capability::Unknown => {
                Err(PlaceError::Remote(RemoteFault::NoConditionalCreate))
            }
        }
    }

    /// Creates a probe object twice; the second must be refused. Both are removed after.
    fn probe_conditional_create(&self) -> Result<Capability, PlaceError> {
        let number = self
            .spool_counter
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name =
            self.bookkeeping_name(&format!("probe-{:016x}-{number:016x}", self.setup.instance));
        let first = self.create_once(&name, b"first")?;
        let (first_status, first_version) = first;
        if first_status != 200 {
            return Ok(Capability::Unknown);
        }
        let (second_status, second_version) = self.create_once(&name, b"second")?;
        self.forget(&name, second_version.as_deref());
        self.forget(&name, first_version.as_deref());
        Ok(match second_status {
            412 => Capability::Yes,
            200 => Capability::No,
            _other => Capability::Unknown,
        })
    }

    fn create_once(&self, name: &str, bytes: &[u8]) -> Result<(u16, Option<String>), PlaceError> {
        let mut call = Call::with_bytes("PUT", Some(name), &[], bytes);
        call.headers
            .push(("if-none-match".to_owned(), "*".to_owned()));
        let response = self.client.call(call)?;
        let status = response.status;
        let version = response.header("x-amz-version-id").map(str::to_owned);
        let _body = response.read_capped(super::request::SMALL_BODY_MAX);
        Ok((status, version.filter(|text| text != "null")))
    }

    /// Deletes a probe object, ignoring failure: it lies in the bookkeeping folder.
    fn forget(&self, name: &str, version: Option<&str>) {
        let query: Vec<(&str, &str)> = version.map(|id| ("versionId", id)).into_iter().collect();
        if let Ok(response) = self.client.call(Call::bare("DELETE", Some(name), &query)) {
            let _body = response.read_capped(super::request::SMALL_BODY_MAX);
        }
    }

    fn probe_object_lock(&self) -> Result<Capability, PlaceError> {
        let response = self
            .client
            .call(Call::bare("GET", None, &[("object-lock", "")]))?;
        if (200..300).contains(&response.status) {
            let text = success_text(response)?;
            let enabled = xml::first(&text, "ObjectLockEnabled").as_deref() == Some("Enabled");
            return Ok(if enabled {
                Capability::Yes
            } else {
                Capability::No
            });
        }
        let not_configured = matches!(
            status_error(response),
            PlaceError::Remote(RemoteFault::Status {
                code: StoreCode::ObjectLockNotConfigured,
                ..
            })
        );
        Ok(if not_configured {
            Capability::No
        } else {
            Capability::Unknown
        })
    }

    fn probe_versioning(&self) -> Result<Capability, PlaceError> {
        let response = self
            .client
            .call(Call::bare("GET", None, &[("versioning", "")]))?;
        if !(200..300).contains(&response.status) {
            let _fault = status_error(response);
            return Ok(Capability::Unknown);
        }
        let text = success_text(response)?;
        let enabled = xml::first(&text, "Status").as_deref() == Some("Enabled");
        Ok(if enabled {
            Capability::Yes
        } else {
            Capability::No
        })
    }
}

/// The place's [`Capabilities`]: an object store has no reflink, rename, folder fsync or page
/// cache, so those are `No`; `fsync_cost` holds the times of small conditional creates, each
/// confirmed by the store before it answered. Store capabilities are in
/// [`S3Place::probe_store`].
pub fn probe(place: &S3Place) -> Result<Capabilities, PlaceError> {
    let samples = place.setup.limits.probe_samples.max(1);
    let mut times: Vec<u64> = Vec::new();
    let block = vec![0x5a_u8; 4_096];
    for sample in 0..samples {
        let name = place.bookkeeping_name(&format!(
            "probe-cost-{:016x}-{sample}",
            place.setup.instance
        ));
        let started = Instant::now();
        let (status, version) = place.create_once(&name, &block)?;
        times.push(u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX));
        place.forget(&name, version.as_deref());
        if status != 200 && status != 412 {
            return Err(PlaceError::Remote(RemoteFault::Status {
                status,
                code: StoreCode::Other,
            }));
        }
    }
    times.sort_unstable();
    let middle = times.len().checked_div(2).unwrap_or(0);
    Ok(Capabilities {
        reflink: Capability::No,
        rename_no_replace: Capability::No,
        directory_sync: Capability::No,
        cache_drop_advice: Capability::No,
        fsync_cost: FsyncCost {
            samples,
            min_ns: times.first().copied().unwrap_or(0),
            median_ns: times.get(middle).copied().unwrap_or(0),
            max_ns: times.last().copied().unwrap_or(0),
        },
    })
}

/// Creates the bucket of `config`, with object lock (and so versioning) when `object_lock`.
/// A bucket this account already owns is fine.
pub fn create_bucket(
    config: &S3Config,
    object_lock: bool,
    wall: Arc<dyn WallClock>,
) -> Result<(), PlaceError> {
    let client = Client {
        endpoint: Endpoint::parse(&config.endpoint)?,
        region: config.region.clone(),
        bucket: config.bucket.clone(),
        credentials: config.credentials.clone(),
        wall,
        timeout: super::S3Limits::default().timeout,
    };
    let mut call = Call::bare("PUT", None, &[]);
    if object_lock {
        call.headers.push((
            "x-amz-bucket-object-lock-enabled".to_owned(),
            "true".to_owned(),
        ));
    }
    let response = client.call(call)?;
    if response.status == 409 {
        let error = status_error(response);
        let owned = matches!(
            error,
            PlaceError::Remote(RemoteFault::Status {
                code: StoreCode::BucketAlreadyOwned,
                ..
            })
        );
        return if owned { Ok(()) } else { Err(error) };
    }
    success(response)
}
