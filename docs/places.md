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

## Sealing (`smriti_store`)

```rust
pub enum PlaceLocation<'a> { Folder(&'a Path), Remote }
impl SealKey { pub fn load(path: &Path, place: PlaceLocation<'_>) -> Result<SealKey, PlaceError>;
               pub fn from_bytes(bytes: [u8; 32]) -> SealKey; pub fn id(&self) -> [u8; 8] }
pub fn write_new_key_file(path: &Path) -> Result<(), PlaceError>;   // "smriti-seal-key 1\n<hex>\n"
impl<P: Place> SealedPlace<P> {
    pub fn new(inner: P, key: SealKey) -> SealedPlace<P>;
    pub fn inner(&self) -> &P;
    pub fn plain_digest(&self, key: &Key) -> Result<(u64, Sha256Bytes), PlaceError>;
}
impl<P: Place> Place for SealedPlace<P> { .. }
pub fn plain_size(sealed: u64) -> Option<u64>;
```

`SealFault`: `KeyOnSamePlace`, `KeyUnreadable`, `KeyMalformed`, `NotSealed`, `WrongKey`,
`Tampered`, `Truncated`, `NoRandomness`, `EscrowMissing`, `EscrowMismatch`, `EscrowMalformed`,
`EscrowOnSamePlace`, `WrongPassphrase`, `PassphraseTooShort`; `SealFault::code()` gives each
its stable snake-case name (`escrow_missing`, ...), which is how `PlaceError` displays it. Off by
default: a place is sealed only when wrapped.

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
impl<P: Place> SealedPlace<P> { pub fn key_id(&self) -> [u8; 8] }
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

**Escrow required.** A `[[place]]` with `seal_key` must also name `seal_escrow = "<bundle>"`,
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

### Crypto-shredding: done and next

Done: `shred_key` destroys a key: it checks the named escrow bundle holds the same key (and
destroys nothing otherwise), overwrites the bundle and the key file with zeros, flushes and
removes them, then records `shredded`. Every copy sealed with the key can no longer be opened;
a place configured with it no longer opens (`key_unreadable`). Overwriting is best effort: flash,
copy-on-write file systems and backups may keep old blocks; the guarantee is that no copy of
the key the archive knows of is left.

Next: a command for it (`seal-key shred`, with the person's approval recorded as for a
removal); a removal certificate that names the shredded key and the objects it sealed, so a
shredded place's copies count as gone; `retired` written when a place moves to a new key, with
re-sealing of its copies; bundles kept off-site recorded by place so all of them are named.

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
