# Places beyond folders, sealing and the restore drill: public signatures

For the CLI and the control API. Everything here is additive: the `Place` trait is unchanged,
and every new place implements it. Errors are `PlaceError` (new variants `Remote(RemoteFault)`
and `Sealing(SealFault)`; new refusals `Refusal::ReadOnly`, `LockedAtStore`, `NotOffered`) or,
for the drill, `EngineError` and `DrillVerifyError`. Every set is a closed enum.

## S3-compatible place (`smriti_store`)

```rust
pub struct S3Config { pub endpoint: String, pub region: String, pub bucket: String,
                      pub root: Prefix, pub credentials: Credentials }
pub struct Credentials { pub access_key: String, pub secret_key: String } // Debug hides the secret
pub enum StoreLock { Off, LegalHold, Retention { mode: RetentionMode, margin: Duration } }
pub enum RetentionMode { Governance, Compliance }
pub struct S3Limits { entries_per_level_max: u32, page_keys: u32, holds_max: u32,
                      buffer_bytes: u32, timeout: Duration, probe_samples: u32 } // Default
pub struct S3Setup { clock, wall, faults, instance: u64, spool: PathBuf, lock: StoreLock,
                     limits: S3Limits }
impl S3Setup { pub fn new(instance: u64, spool: PathBuf) -> S3Setup }

impl S3Place {
    pub fn create(config: &S3Config, id: PlaceId, setup: S3Setup) -> Result<S3Place, PlaceError>;
    pub fn open(config: &S3Config, setup: S3Setup) -> Result<S3Place, PlaceError>;
    pub fn probe_store(&self) -> Result<StoreCapabilities, PlaceError>;
    pub fn sweep_spool(&self) -> Result<u64, PlaceError>;
}
impl Place for S3Place { .. }
pub struct StoreCapabilities { pub conditional_create: Capability, pub object_lock: Capability,
                               pub versioning: Capability }
pub fn create_bucket(config: &S3Config, object_lock: bool, wall: Arc<dyn WallClock>)
    -> Result<(), PlaceError>;
```

- `endpoint` is `http://host:port`; `https://` answers `RemoteFault::SchemeNotSupported` (put a
  TLS terminator in front).
- `open`/`create` refuse a store without conditional create: `RemoteFault::NoConditionalCreate`.
- `spool` is a local folder, one per place; `sweep_spool` clears what a crash left.
- Removal under a store lock answers `Refused(LockedAtStore)`; with `StoreLock::Retention`, the
  store keeps the object until the hold's end plus `margin`, after a restart too.
- Store errors: `RemoteFault::Status { status, code: StoreCode }`, `StoreCode` a closed list
  (`AccessDenied`, `SignatureDoesNotMatch`, `InvalidAccessKeyId`, `NoSuchBucket`, ..., `Other`).

## S3 places in the engine (`smriti_engine`, `[[place]] kind = "s3"`)

An S3-compatible bucket is a place of the archive that holds **ciphertext only**: the engine
keeps it as `SealedPlace<S3Place>`, so every object it writes there (copies, manifests,
sidecars, journal records, decisions, the volume log, drill records) is sealed first. Opt-in:
an archive without S3 places is unchanged, byte for byte.

```rust
pub struct S3Spec { pub endpoint: String, pub region: String, pub bucket: String,
                    pub prefix: String, pub access_key_env: String,
                    pub secret_key_env: String, pub path_style: bool }
impl S3Spec {
    pub fn new(endpoint: &str, bucket: &str, access_key_env: &str, secret_key_env: &str) -> Self;
    pub fn with_region(self, region: &str) -> S3Spec;   // default "us-east-1"
    pub fn with_prefix(self, prefix: &str) -> S3Spec;   // default "": the whole bucket
    pub fn check(&self) -> Result<(), S3Refusal>;
}
impl PlaceSpec { pub fn with_s3(self, s3: S3Spec) -> PlaceSpec;   // pub s3: Option<S3Spec>
                 pub fn check_s3(&self) -> Result<(), S3Refusal> }
pub enum S3Refusal { NotSealed, Removable, HttpsNotBuiltIn, PlainHttpOffHost, BadEndpoint,
                     VirtualHostedNotBuiltIn, BadBucket, BadPrefix, BadRegion,
                     BadVariableName(String), CredentialMissing(String) }
impl S3Refusal { pub fn code(&self) -> &'static str }    // "s3_not_sealed", ...
EngineError::S3 { place: PlaceId, refusal: S3Refusal }
```

In the configuration file (relative paths from the file's folder; `root` is the local spool
folder the place's creates stream from, holding sealed bytes only, never a copy):

```toml
[[place]]
name = "offsite"
kind = "s3"
root = "spool/offsite"
id = "70000000-0000-4000-8000-000000000003"
site = "elsewhere"
device = "bucket"
volume = "bucket-1"
seal_key = "keys/offsite.key"
seal_escrow = "keys/offsite.escrow"

[place.s3]
endpoint = "http://127.0.0.1:9000"   # the store, or a TLS terminator, on this host
bucket = "archive-copies"            # must exist
prefix = "archive-1"                 # optional
region = "us-east-1"                 # optional
access_key_env = "OFFSITE_ACCESS_KEY"   # names of environment variables, never the keys
secret_key_env = "OFFSITE_SECRET_KEY"
path_style = true                    # optional; only true is built in
```

**Refused at load** (`smriti verify` and every command; exit 1) and again at opening, before
anything is sent: no `seal_key` or no `seal_escrow` (`s3_not_sealed`); `removable = true`
(`s3_removable`); `https://` (`s3_https_not_built_in`: the client speaks `http://` only, so a
remote store is reached through a TLS terminator on this host); `http://` to any host but
`localhost` or a loopback address (`s3_plain_http_off_host`); a user name in the endpoint or a
bad port (`s3_bad_endpoint`); `path_style = false`; a bucket that is not 3 to 63 lowercase
letters, digits, `-` and `.`; a prefix that is not a key prefix; an empty region; a variable
name that is not `[A-Z_][A-Z0-9_]*` (`s3_bad_variable_name`, so a key written where its
variable's name belongs is caught); `kind = "s3"` without `[place.s3]`, or the table without
the kind. At opening, a variable not set is `s3_credential_missing`. The key file and bundle are
checked as for a sealed folder (`escrow_missing`, `escrow_mismatch`), with
`PlaceLocation::Remote`. The key ledger records `sealed` for the S3 place.

At opening, a bucket folder that is not a place yet is made one with the configured id (the
bucket itself must exist), the id is checked (`WrongPlace`), and the native layout's
declaration files are laid down in clear: they describe the layout and say nothing of any
object. The place id object (`.smriti/place-id`) is in clear too.

What each engine feature does at an S3 place:

| Feature | At an S3 place |
| --- | --- |
| Writing a copy (publish), read-back | Works: a conditional create (`If-None-Match: *`) of the sealed bytes, then a fresh `GET`, opened and hashed against the plain SHA-256 |
| Scheduled checks, read-backs, fetch (`Engine::copies`, the control API) | Work through the seal; a check reads the whole object back from the store |
| Holds | Work in the running instance's table, as at a folder place (`StoreLock::Off`); the store's object lock is not configurable from `[[place]]` yet |
| Removal, setting a damaged copy aside | Work through the `Place` trait (`DELETE`; refused while held or past the core's last moment) |
| Clean-up of temporary files | No temporary files at the store: the wish sweeps the local spool (`sweep_spool`) |
| Journal, decisions, volume log, drill records | Written at the bucket, sealed, like the copies |
| Rebuild of the index (`rebuild_index`, `smriti rebuild-index`) and of the governance book | Work through the seal, from the bucket alone too: the off-site copy is enough to rebuild the index (the key and its escrow bundle are needed) |
| Head anchor view, `conflicts`, `preview`, `resolve` | Work through the seal (records set aside and written at the bucket, sealed) |
| Restore drill | Works: copies are restored through the seal and the record kept at the bucket, sealed |
| `RestoreFromPlace(<folder>)` of a resolution | A folder path only; an S3 place cannot be named as the source (not yet) |
| `Engine::place` (the folder underneath) | None: an S3 place has no folder |
| Reflink views (`clone_to`) | Refused (`CloneRefused(NotByThisPlace)`), as for every sealed place |
| `smriti status` | Reads the folder places it can see; S3 places are listed but not read (it would need the store). `rebuild-index` reads every place, S3 places included |
| An unreachable store at opening | Opening stops with `EngineError::Place { error: PlaceError::Remote(..) }`. Not yet: opening with the S3 place away and attaching it when the store answers again |

The same reading path serves the rebuild, the governance book, the head anchor's view and the
resolution of conflicts for every place: a sealed folder place's journal is read through its
seal there as well (it was read raw before; its records are sealed since sealing began).

Not yet: HTTPS in the client (a TLS terminator on this host stands in; see
[encryption.md](encryption.md#not-built-yet) for why), virtual-hosted
requests, the store's object lock (legal hold, retention) from the configuration, opening with
an unreachable store as away, and an S3 place as the source of a resolution's restore.

## Sealing (`smriti_store`)

The design, the file formats with their byte layouts, the data-key store, tenants, migration
and the operator's guide to escrow, rotation and shredding are in
[encryption.md](encryption.md).

```rust
pub enum PlaceLocation<'a> { Folder(&'a Path), Remote }
impl SealKey { pub fn load(path: &Path, place: PlaceLocation<'_>) -> Result<SealKey, PlaceError>;
               pub fn from_bytes(bytes: [u8; 32]) -> SealKey; pub fn random() -> Result<SealKey, PlaceError>;
               pub fn id(&self) -> [u8; 8] }               // wiped when dropped
pub fn write_new_key_file(path: &Path) -> Result<(), PlaceError>;   // "smriti-seal-key 1\n<hex>\n", 0600
pub struct DataKey;  pub struct DataKeyId(pub [u8; 16]);
pub enum Owner { Object([u8; 32]), Archive }
pub struct FileKey { pub id: DataKeyId, pub key: DataKey, pub owner: Owner }
pub trait FileKeys: Send + Sync {
    fn for_new(&self, key: &Key) -> Result<FileKey, PlaceError>;
    fn for_existing(&self, id: &DataKeyId) -> Result<FileKey, PlaceError>;
}
pub fn wrap_data_key(kek: &SealKey, key: &DataKey) -> Result<[u8; 40], PlaceError>;   // AES-KW
pub fn unwrap_data_key(kek: &SealKey, wrapped: &[u8; 40]) -> Result<DataKey, PlaceError>;
pub struct MemoryKeys;                       // one key in memory: contract runs and tests only
impl<P: Place> SealedPlace<P> {
    pub fn new(inner: P, keys: Arc<dyn FileKeys>) -> SealedPlace<P>;      // seals in format 2
    pub fn with_legacy_key(self, key: SealKey) -> SealedPlace<P>;         // reads format 1 too
    pub fn read_only_legacy(inner: P, key: SealKey) -> SealedPlace<P>;    // writes refused
    pub fn legacy_key_id(&self) -> Option<[u8; 8]>;
    pub fn inner(&self) -> &P;
    pub fn plain_digest(&self, key: &Key) -> Result<(u64, Sha256Bytes), PlaceError>;
}
impl<P: Place> Place for SealedPlace<P> { .. }
pub fn plain_size(sealed: u64) -> Option<u64>;
```

`SealFault`: `KeyOnSamePlace`, `KeyUnreadable`, `KeyMalformed`, `NotSealed`, `WrongKey`,
`Tampered`, `Truncated`, `NoRandomness`, `EscrowMissing`, `EscrowMismatch`, `EscrowMalformed`,
`EscrowOnSamePlace`, `WrongPassphrase`, `PassphraseTooShort`, `KeyDestroyed`, `KeyUnknown`,
`NoDataKeys`; `SealFault::code()` gives each its stable snake-case name (`escrow_missing`,
...), which is how `PlaceError` displays it. Off by default: a place is sealed only when
wrapped. A sealed place's receipt carries the copy's ciphertext digest (`sealed_sha256`).

### Key escrow (`smriti_store`)

```rust
pub struct Passphrase;                     // wiped when dropped; Debug prints nothing of it
impl Passphrase { pub fn new(text: String) -> Result<Passphrase, PlaceError> }
pub struct EscrowCost { pub memory_kib: u32, pub passes: u32, pub lanes: u32 } // Default 64 MiB, 3, 1
pub fn write_escrow(key: &SealKey, passphrase: &Passphrase, path: &Path)
    -> Result<Sha256Bytes, PlaceError>;    // the bundle's SHA-256
pub fn write_escrow_with(key, passphrase, path, cost: EscrowCost) -> Result<Sha256Bytes, PlaceError>;
pub fn escrow_key_id(path: &Path) -> Result<[u8; 8], PlaceError>;      // no passphrase needed
pub fn check_escrow(bundle: &Path, key: &SealKey, place: PlaceLocation<'_>) -> Result<(), PlaceError>;
pub fn open_escrow(path: &Path, passphrase: &Passphrase) -> Result<SealKey, PlaceError>;
pub fn restore_key_file(bundle: &Path, passphrase: &Passphrase, key_file: &Path)
    -> Result<SealKey, PlaceError>;
pub fn write_key_file(path: &Path, key: &SealKey) -> Result<(), PlaceError>;
```

The bundle is six lines of text:

```text
smriti-seal-escrow 1
key <16 hex: the key id>
argon2id <memory KiB> <passes> <lanes>
salt <32 hex>
nonce <48 hex>
sealed <96 hex: the 32-byte key sealed by XChaCha20-Poly1305, and its tag>
```

The wrapping key is Argon2id (version 0x13) of the passphrase and salt; the first four lines
are the associated data, so a changed id, cost or salt fails like a wrong passphrase. A bundle
asking for more than 1 GiB, 16 passes or 8 lanes is malformed. A passphrase must have at least
12 bytes to seal a bundle.

The same bundle format escrows tenants' KEKs (`seal-key tenant escrow`, see
[encryption.md](encryption.md)).

**Escrow required.** A `[[place]]` with `seal_key` (an old place key) must also name `seal_escrow = "<bundle>"`,
outside the place. At opening the engine reads the bundle's key id (no passphrase) and refuses
the place with `EngineError::Place { error: PlaceError::Sealing(..) }`: `EscrowMissing` when no
bundle is named or it is not there, `EscrowMismatch` when it holds another key,
`EscrowOnSamePlace` when it lies inside the place. Places without `seal_key` are untouched.

**Commands.** `smriti seal-key new <file>`, `seal-key escrow <keyfile> <bundle>`,
`seal-key restore <bundle> <keyfile>`, `seal-key check <keyfile> <bundle>` and
`seal-key ledger [--json]`. The passphrase is read from the variable named by
`--passphrase-env <NAME>`, else from one line of standard input; never from an argument, and
never printed. A refused key or bundle exits 22. `check` opens the bundle with the passphrase
and compares the keys, writing nothing.

### Key ledger (`smriti_engine`)

```rust
pub const KEY_LEDGER_FILE: &str = "seal-keys.ledger";   // in the home folder, never at a place
pub enum KeyEvent { Created(KeyId), Escrowed { key: KeyId, bundle: [u8; 32] },
                    Sealed { key: KeyId, place: PlaceId }, Retired(KeyId), Shredded(KeyId) }
pub struct LedgerLine { pub seq: u64, pub at_ms: u64, pub event: KeyEvent }
pub fn append_key_event(home: &Path, at_ms: u64, event: KeyEvent) -> Result<LedgerLine, EngineError>;
pub fn read_key_ledger(home: &Path) -> Result<Vec<LedgerLine>, EngineError>;
pub fn shred_key(home: &Path, key_file: &Path, escrow: Option<&Path>, at_ms: u64)
    -> Result<KeyId, EngineError>;
```

One line an event, like the control log: `<seq> <ms> created <key id>`, `escrowed <key id>
<bundle sha256>`, `sealed <key id> <place hex>`, `retired <key id>`, `shredded <key id>`, closed
by ` #<16 hex FNV-1a of the rest>`, flushed before the call returns. Numbers run from 1 without
holes. A torn last line is left out and cut before the next append; a bad line before the end is
damage (`EngineError::Home`, "read key ledger"). `seal-key new` and `escrow` append under the
home lock; the engine appends `sealed` at opening, once per key and place. No ledger file is
made while no place is sealed.

### Crypto-shredding

`shred_key` destroys a place's own old key and its bundle (as before). With per-object keys,
`Engine::shred_object_key` and `Engine::shred_tenant_keys` destroy an object's data key or a
tenant's KEKs, `seal-key shred ... --approve` runs them, and removal certificates name the keys
destroyed: see [encryption.md](encryption.md#crypto-shredding).

## Read-only external place (`smriti_store`)

```rust
pub struct ExternalConfig { pub id: PlaceId, pub base: String, pub template: String,
                            pub listing: Option<String>, pub digest: DigestHeader,
                            pub domain: String }
pub enum DigestHeader { None, HexSha256(String), ReprDigest }
pub struct ExternalLimits { timeout: Duration, listing_entries_max: u32,
                            listing_bytes_max: u64, buffer_bytes: u32 } // Default
impl ExternalPlace {
    pub fn new(config: ExternalConfig, limits: ExternalLimits) -> Result<Self, PlaceError>;
    pub fn with_clock(self, clock: Arc<dyn MonotonicClock>) -> Self;
    pub fn domain(&self) -> &str;
    pub fn check(&self, key: &Key, expected: &Sha256Bytes, mode: CheckMode)
        -> Result<ExternalCheck, PlaceError>;
}
pub enum CheckMode { DigestHeader, FullGet }
pub enum ExternalCheck { Matches(CheckedBy), Differs(CheckedBy), Missing, NoDigestHeader }
pub enum CheckedBy { DigestHeader, FullHash }
pub struct CheckSchedule { pub every: Duration, pub full_every: u32 }
impl CheckSchedule { pub fn due(&self, last: Option<Mono>, now: Mono) -> bool;
                     pub fn mode(&self, number: u64) -> CheckMode }
```

`put_new`, `hold`, `hold_status`, `remove` answer `Refused(ReadOnly)` without sending anything;
`list` without a listing address answers `Refused(NotOffered)`.

## Restore drill (`smriti_engine::drill`)

```rust
pub enum Selection { Seeded { seed: u64, count: u32 }, Chosen(Vec<ObjectId>) }
pub struct DrillSource<'a> { pub place: &'a dyn Place }
pub struct DrillRequest<'a> { pub selection: Selection, pub scratch: &'a Path,
                              pub key: &'a DrillKey, pub extra: Vec<DrillSource<'a>>,
                              pub clock: &'a dyn HostClock }
impl Engine { pub fn drill(&self, request: DrillRequest<'_>) -> Result<SignedDrill, EngineError> }
pub struct SignedDrill { pub record: DrillRecord, pub bytes: Vec<u8>, pub key: Key }
pub fn verify_drill(bytes: &[u8], public: &[u8; 32]) -> Result<DrillRecord, DrillVerifyError>;
pub fn read_drill_records(place: &dyn Place) -> Result<Vec<Vec<u8>>, PlaceError>;
pub fn run_drill(plan: &DrillPlan<'_>, candidates: impl Iterator<Item = ObjectId>) -> DrillRecord;
pub fn sign_record(record: &DrillRecord, key: &DrillKey) -> Vec<u8>;
impl DrillKey { pub fn load(path: &Path) -> Result<DrillKey, DrillKeyError>;
                pub fn write_new(path: &Path) -> Result<DrillKey, DrillKeyError>;
                pub fn public(&self) -> [u8; 32] }
pub struct DrillRecord { selection, started_ms, finished_ms, journal_head: Option<JournalHead>,
                         objects, places, results: Vec<DrillResult>, verdicts: Vec<PlaceVerdict> }
pub enum Outcome { Restored, Missing, Damaged, Failed(DrillFailure) }
pub enum DrillFailure { Unreachable, Refused, Sealing, Io, Scratch }
pub enum Verdict { ProvedRestorable, NotProved, NothingTried }
pub enum DrillVerifyError { NotARecord, WrongSigner, BadSignature, Malformed(u32),
                            VerdictsDisagree }
```

The record is plain lines (`smriti-drill-record 1`, `selection`, `started`, `finished`,
`journal`, `object`, `place`, `result`, `verdict`, `signer`, `signature`), kept at every place of
the engine as `drills/<started ms, 20 digits>-<16 hex of its SHA-256>.drill`. The drill key file
is `smriti-drill-key 1\n<64 hex of the ed25519 seed>\n`.
