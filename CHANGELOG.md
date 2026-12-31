# Changelog

All notable changes are listed here. Versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [2.0.0-rc.1] - 2026-12-31

### Upgrading from 1.0.1

These changes break the public API of crates published at 1.0.1, so this release is 2.0.0 for
the whole workspace, and is meant to be the last break for a long while:

- **smriti-store:** `SealedPlace::new(inner, SealKey)` became `SealedPlace::new(inner,
  Arc<dyn FileKeys>)`; a place's old key is given by `with_legacy_key` (reads format 1 too) or
  `read_only_legacy` (reads only; every write refused with `no_data_keys`). `key_id` became
  `legacy_key_id`. `SealingReader::new` and `OpeningReader::new` are no longer public: seal and
  open through `SealedPlace`. `SealedMaker` takes `keys` (`MemoryKeys::new()` for a contract
  run). `SealFault` has new variants, and `Receipt` a new field (`sealed_sha256`: set it to
  `None` in a `Place` of your own).
- **smriti-core:** `CertificateBody` has a new field, `keys_destroyed` (empty from the core).
- **smriti-engine:** `EngineError` has the new variant `Keys`; a sealed place needs the
  archive's KEK, made and escrowed (`smriti seal-key tenant new archive`, then `tenant escrow`),
  before it opens.

- **Every crate:** public error and fault enums are `#[non_exhaustive]` (`PlaceError`,
  `SealFault`, `Refusal`, `RemoteFault`, `VolumeError`, `EngineError`, `KeyError`, `S3Refusal`,
  `GovernanceError`, `DecodeError`, `Refused`, `WishFailure`, `LayoutError`, `ViewError`,
  `ControlError`, `WireError`, the API's `Code` and the other `*Error`, `*Problem` and
  `*Refusal` enums), and so are the growing lists `KeyEvent` and `DestroyedKey`: a `match`
  outside the crate needs a `_` arm. So are structs likely to gain
  fields (`Receipt`, `CertificateBody`, `EngineConfig`, `PlaceSpec`, `S3Spec`, `SettingsDraft`,
  `ApiConfig`, `ControlConfig`, `TelemetryConfig`, `CompareConfig`, `TransferConfig`, the
  governance `Plan` and the reports): build them with their constructor or `Default` and set
  fields, not with a struct expression (`EngineConfig::new(home, settings, places)`).

A compatible path for `SealedPlace::new` alone was weighed and left out: the release breaks
the API elsewhere anyway, so keeping one old constructor would not make it compatible.




### Encryption at rest with per-object keys under tenants' keys

- **smriti-store:** sealed files of format 2: one random data key per object (and one for the
  archive's bookkeeping), AES-256-GCM in 64 KiB chunks under a key HKDF-SHA256 derives per
  file, the nonce `prefix ‖ chunk ‖ last flag`, and associated data binding the header, the
  object id, the place key, the chunk number and the last-chunk flag. Data keys are wrapped by
  AES Key Wrap (RFC 3394) and named in each file by a random id; a place holds ciphertext only
  and never a key. Adds `aes-gcm` 0.11.1, `aes-kw` 0.3.1 and `hkdf` 0.13.0 (RustCrypto). New:
  `FileKeys`, `FileKey`, `DataKey`, `DataKeyId`, `Owner`, `MemoryKeys`, `wrap_data_key`,
  `unwrap_data_key`, `Receipt::sealed_sha256` (a sealed copy's ciphertext digest), and the
  faults `key_destroyed`, `key_unknown`, `no_data_keys`. Keys are wiped from memory when
  dropped; key files are written mode 0600 on unix.
- **Migration:** copies sealed by a place's own key (format 1, XChaCha20-Poly1305) are still
  read with that key; nothing is sealed in format 1 again.
- **smriti-engine:** the home's key ring (`KeyRing`): data keys in `data-keys/`, tenants'
  key-encryption keys in `tenant-keys/` (0600), the `KeyWrapping` trait as the seam for a KMS or
  HSM (rewrap only) with `LocalKeks` shipped. A place is sealed by `PlaceSpec::with_tenant_keys`
  (a place keeping its old `seal_key` is too). The tenant is the object's `tenant` label as the
  offer carries it, else the archive's (`archive`). A sealed archive does not open, and intake
  for a tenant is refused, until the tenant's key has a confirmed escrow (`escrow_missing`); a
  label naming another tenant than the object's key is `tenant_mismatch`. `new_tenant_key`,
  `escrow_tenant_key` (the bundle opened again before the escrow counts), `rewrap_tenant`
  (rewraps data keys, retires older keys, touches no copy), `Engine::shred_object_key` and
  `Engine::shred_tenant_keys` (refused while the archive holds the object, and for the
  archive's own key). The key ledger records `tenant-key-created`, `rewrapped`,
  `tenant-key-destroyed`, `data-key-destroyed` and `key-copy-left`.
- **Key shelves:** every wrapped data key is also kept at each online place (`keys/<id>/<kek>`,
  create-only, its description sealed under the data key), so the home is no single point of
  failure: `recover_tenant` (`smriti seal-key recover <tenant> <bundle>`) rebuilds the home's
  data keys from one KEK's escrow bundle and any one surviving place. `Engine::reshelve`
  (`smriti seal-key shelve`, run by `tenant rewrap`) keeps the shelves under the current KEKs.
  Shredding an object's key takes it off every shelf in reach; the certificate names each shelf
  out of reach (`DestroyedKey::KeyCopyLeft`, "key copy left at <place>"). A returning place is
  cleaned when it is attached, before it serves a read (`key-copy-removed`,
  `DestroyedKey::KeyCopyRemoved`). Every place that ever held a shelf is recorded in the
  ledger (`places-tracked`, `shelf-place`), so a place taken out of the configuration is named
  as "key copy may be left" or "copy may be left" (`KeyCopyMayBeLeft`, `CopyMayBeLeft`), and a
  key made before places were tracked as covering configured places only.
- **smriti-core:** a removal certificate names the keys destroyed before it was issued
  (`CertificateBody::keys_destroyed`, `DestroyedKey`); one without them keeps its former bytes
  and signature.
- **smriti-cli:** `[[place]] sealed = true`; `smriti seal-key tenant new|escrow|rewrap|list`;
  `smriti seal-key recover` and `seal-key shelve`;
  `smriti seal-key shred --object <id> | --tenant <name> [--escrow <bundle>]... --approve`.
  Key refusals exit 22.
- **smriti-api:** `409 escrow_missing` and `409 key_refused` (`details.reason`); a certificate
  shows `keys_destroyed` and each left copy's `state` ("left, keys destroyed").
- Docs: [docs/encryption.md](docs/encryption.md) (formats, design, operator guide for escrow,
  rotation and shredding). Not built: HTTPS in the S3 client (it stays `http://` to this host;
  a TLS stack is too large a new dependency), sealed removable volumes.

## [1.0.1] - 2026-12-27

The first release on crates.io. The code is 1.0.0's. The 1.0.0 tag was never published: its
release run stopped because GitHub's runners give /dev/shm several gigabytes, so the acceptance
tests' small place (64 MiB) never filled. CI and the release now mount /dev/shm at 64 MiB on
Linux before the tests, so those tests run there as they do in acceptance.

## [1.0.0] - 2026-12-27

The first release. Nine crates, published together:

- **smriti-core:** the archive as a pure state machine, with no clock, thread, input, output
  or dependency. `Archive::step(now, command)` returns numbered events, wishes with deadlines
  and the next deadline.
  - Objects are named by the SHA-256 of the whole file. Places are named by UUID, inside a
    declared tree of sites, devices and volumes.
  - The journal is a chain of batched records per writer. A record commits once enough places
    hold it, and it is merged at opening, where conflicts and gaps stop for a person.
  - Safe write, check, repair and removal. Removal needs approval, held and checked witnesses
    and holder-measured holds. Per-copy checks are bounded requests.
  - Governance: placement policy with a minimum of approvers, removals with reasons, a holding
    area, retention and a due list.
  - A bounded window, queues and journal batch. Refusals are typed, and each conflict comes
    with its path forward.
  - A journal record that every place refuses waits a pause that doubles per failed round, from
    1 s to at most 60 s, and ends early when a place attaches. So an archive whose places are all
    full rests instead of spinning.
  - Attack tests for every guarantee, each broken once on purpose. A seeded simulator lists
    every failing seed.
- **smriti-store:** the create-only `Place` interface, the folder place (temporary file, fsync,
  rename without replacing, read back and compare), the removable-volume place, and a contract
  suite every place must pass.
- **smriti-layout:** the native layout (OCFL storage extension 0004) and the adopted layout,
  which reads an existing tree and its JSON manifests in place, writing nothing. Includes a
  seeded generator of invented trees.
- **smriti-engine:** runs the core against real places, keeps the index, rebuilds it from the
  files alone, and attaches removable volumes.
- **smriti-sync:** compares two engines by rateless IBLT and moves what is missing.
- **smriti-control:** jobs with progress and an ETA, pause, resume, cancel, priority, and place
  telemetry.
- **smriti-api:** the daemon's control API, HTTP/1.1 and JSON on a unix socket or loopback TCP,
  with a bearer token.
  - Commands are idempotent. A read-only mode is available.
  - Verify-only read-back and certificates (issue and verify).
  - Volume custody, governance and conflict preview and resolution.
  - Reserved endpoints answer `not_built`, naming their feature.
- **smriti-views:** people's views of an archive as folder trees of reflink clones.
- **smriti-cli:** the `smriti` program, also installed as `smr`.
  - Commands: `init`, `verify`, `adopt`, `add`, `status`, `check`, `show`, `remove`,
    `rebuild-index`, `conflicts`, `resolve`, `run` (the daemon) and `completions`.
  - Standard `--help`, and exit codes that say whether the run is complete.

See "Not built, not proven in 1.0.0" in the README for what this release does not do.

[2.0.0-rc.1]: https://github.com/fahara02/symlab-smriti/releases/tag/v2.0.0-rc.1
[1.0.1]: https://github.com/fahara02/symlab-smriti/releases/tag/v1.0.1
[1.0.0]: https://github.com/fahara02/symlab-smriti/releases/tag/v1.0.0
