# Encryption at rest: per-object keys, tenants, escrow and crypto-shredding

A sealed place holds **ciphertext only**. Each object is sealed with its own random data key;
data keys are wrapped by their tenant's key-encryption key (KEK); KEKs live in Smriti's home,
each escrowed offline under a passphrase kept apart. No key, wrapped or not, is ever written to
a place, so destroying a key in the home reaches every copy, those on a disk in a drawer and in
a bucket out of reach included. Object identity is unchanged: the SHA-256 of the plain bytes.

Requirements: REQ-SEAL-001..009, REQ-ENGINE-013..024, REQ-CLI-017..019, REQ-API-027
([requirements.md](requirements.md)). Public signatures of the store's sealing are in
[places.md](places.md#sealing-smriti_store).

## Keys

| Key | What it is | Where it lives |
|---|---|---|
| Data key | 32 random bytes, one per object (all its files, at every place), and one for the archive's bookkeeping (journal records, decisions, declarations, the volume log, drill records) | The home only, wrapped: `data-keys/` |
| KEK | 32 random bytes, one or more per tenant; the newest neither retired nor destroyed is current | The home: `tenant-keys/<tenant>/<kek id>.key`, mode 0600 (folder 0700) on unix; and offline in its escrow bundle |
| Passphrase | What seals an escrow bundle (Argon2id) | With a person, never with the bundle |
| A place's own old key (format 1) | The `seal_key` of a place sealed before per-object keys | Outside the place, with its escrow bundle; read only now |

Every key in memory is wiped when dropped (`zeroize`); none is ever printed.

**Tenants.** An object's tenant is the value of its `tenant` label as the intake request
carries it: the labels of `POST /v1/offer`, the `Smriti-Labels` header of `POST
/v1/offer/upload`, or `Engine::offer_labelled`. Without one, the object keeps the tenant its
data key already has, else it is the archive's own tenant, `archive`, which also owns the
bookkeeping. This is the field Smriti's upload API already carries; no new request field was
added. A tenant name is 1 to 64 bytes of `a-z`, `0-9`, `.`, `_`, `-`, starting with a letter
or a digit. The tenant is fixed when the object's data key is made: a later label naming
another tenant is refused (`tenant_mismatch`). One object (one SHA-256) has one data key and
so one tenant; the same bytes offered for a second tenant are refused (`tenant_mismatch`)
rather than silently shared, since shredding one tenant would then reach the other's copy.

## The sealed file, format 2

```text
offset  bytes  field
0       16     magic "smriti-sealed-2\n"
16      16     data key id (random; names the wrapped key in the home)
32      16     salt (random, per file)
48       7     nonce prefix (random, per file)
55       4     plain bytes per chunk, u32 big-endian: 65 536
59       5     zeros
64      ...    chunks: AES-256-GCM(up to 64 KiB of plain bytes) ‖ 16-byte tag
```

- File key: `HKDF-SHA256(salt, data key, info = "smriti-sealed-2 file key")`, 32 bytes. One data
  key seals many files (four per object at every place, and set-aside copies); each file has
  its own key, as in Tink's AES-GCM-HKDF streaming.
- Nonce of chunk `i`: `prefix (7) ‖ i (u32 big-endian) ‖ last (1 byte, 1 on the last chunk)`.
  Under one file key no nonce repeats; chunk numbers stop at 2^32 (256 TiB).
- Associated data of chunk `i`: `header (64) ‖ owner (32: the object's plain SHA-256, zeros
  for the bookkeeping) ‖ SHA-256("smriti-sealed-2 place key\n" ‖ place key) (32) ‖ i (4) ‖ last
  (1)`. A chunk changed, reordered, cut off (the last flag), extended, moved to another file or
  opened as another object's fails authentication (`tampered`).
- Size: 64 bytes of header and 16 per chunk, as in format 1, so the sealed size gives the plain
  size alone (`plain_size`).

Each copy of an object has its own salt and prefix, so its own ciphertext. **Ciphertext digest
per copy:** the place's read-back after a create hashes the stored (sealed) bytes; the receipt
carries that digest (`Receipt::sealed_sha256`) beside the plain SHA-256 that names the object,
and the engine records it in the home (`data-keys/copies/<fan>/<object hex>`, one line `<place
hex> <sha256>` per copy written; `KeyRing::copy_digests`). A copy can so be checked against
its stored bytes without any key. Shredding an object's data key removes these lines too.

## The data-key store (in the home)

```text
data-keys/<first byte of id, hex>/<id hex>.dk     one entry per data key
data-keys/objects/<first byte, hex>/<object hex>  the id of the object's data key
data-keys/archive                                 the id of the bookkeeping data key
data-keys/copies/<first byte, hex>/<object hex>   the ciphertext digest of each sealed copy
```

An entry, line by line:

```text
smriti-data-key 1
tenant <name>
owner object <64 hex>          or: owner archive
kek <16 hex: the KEK id>
wrapped <80 hex: AES-KW (RFC 3394) of the data key under that KEK>
created <ms since 1970>
```

Entries are written create-only and synced, entry first, pointer second; a rewrap writes an
entry anew beside it and renames it over. A data key's creation is recorded by its entry (with
its moment), not by a ledger line, so the ledger stays small with millions of objects; its
destruction is a ledger line.

## The key ledger (in the home)

`seal-keys.ledger`, never at a place. One checksummed, numbered line per event:

```text
<seq> <ms> tenant-key-created <tenant> <kek id>
<seq> <ms> escrowed <kek id> <bundle sha256>
<seq> <ms> rewrapped <tenant> <from kek> <to kek> <count>
<seq> <ms> retired <kek id>
<seq> <ms> tenant-key-destroyed <tenant> <kek id>
<seq> <ms> data-key-destroyed <data key id> <object>
```

The events of a place's own old key (`created`, `escrowed`, `sealed`, `retired`, `shredded`)
read as before. The key ring reads the ledger again whenever it grew, so a KEK made, escrowed
or retired by the command line is seen by a running daemon at its next file.

## The KMS/HSM seam

```rust
pub trait KeyWrapping: Send + Sync {
    fn current(&self, tenant: &TenantName) -> Result<KeyId, WrapError>;
    fn wrap(&self, tenant: &TenantName, kek: &KeyId, key: &DataKey) -> Result<[u8; 40], WrapError>;
    fn unwrap(&self, tenant: &TenantName, kek: &KeyId, wrapped: &[u8; 40]) -> Result<DataKey, WrapError>;
    fn rewrap(&self, tenant: &TenantName, keks: (&KeyId, &KeyId), wrapped: &[u8; 40])
        -> Result<[u8; 40], WrapError>;              // default: unwrap then wrap
}
pub struct LocalKeks;                                 // shipped: the KEK files in the home
impl KeyRing { pub fn with_wrapping(home: &Path, wrapping: Box<dyn KeyWrapping>) -> ..; }
pub fn rewrap_tenant_with(home: &Path, tenant: &TenantName, wrapping: &dyn KeyWrapping, at_ms: u64);
```

A KMS or an HSM implements wrapping only: it never sees a byte of data, and retiring one of its
keys rewraps the small entries in the home without re-encrypting a copy.

## Migration from format 1

Copies sealed by a place's own key (`seal_key`, XChaCha20-Poly1305, format 1) stay readable:
a `[[place]]` keeping its `seal_key` and `seal_escrow` reads its format-1 files with that key
(the escrow still checked at opening) and seals every new file in format 2 with the home's
data keys. Nothing is ever sealed in format 1 again; a place given only its old key (a reader
without the home) reads and refuses every write (`no_data_keys`). Old copies are not rewritten:
they stay in format 1 until the place's copy is replaced (a repair, or a new place filled), and
keep needing the place key and its escrow until then. The archive's own KEK must be made and
escrowed before such a place opens again.

## Operator guide

### First set-up of a sealed archive

```sh
smriti seal-key tenant new archive                     # the archive's own KEK
smriti seal-key tenant escrow archive /media/escrow/archive-1.escrow --passphrase-env SMRITI_ESCROW
#   then: put the bundle on offline media, keep the passphrase apart, record where both are
```

and mark places `sealed = true` in the configuration (an S3 place must be sealed). The engine
does not open a sealed archive until the archive's KEK is escrowed (`escrow_missing`). The
escrow command opens the bundle again with the passphrase and compares before it records the
escrow: a bundle that is recorded is known to open.

### A new tenant

```sh
smriti seal-key tenant new office-2
smriti seal-key tenant escrow office-2 /media/escrow/office-2-1.escrow --passphrase-env SMRITI_ESCROW
```

Until the escrow is recorded, offers labelled `tenant=office-2` are refused with
`escrow_missing` (HTTP 409, retryable), so nothing is ever sealed under a key that could be
lost with the home.

### Rotation (retiring a KEK)

```sh
smriti seal-key tenant new office-2                    # the new KEK becomes current
smriti seal-key tenant escrow office-2 /media/escrow/office-2-2.escrow --passphrase-env SMRITI_ESCROW
smriti seal-key tenant rewrap office-2                 # every data key rewrapped; old KEK retired
smriti seal-key tenant list
```

Between `new` and `escrow`, intake for the tenant waits (`escrow_missing`). `rewrap` refuses
to rewrap onto a KEK without escrow, touches no copy at any place, and may be run again after a
stop. The retired KEK file stays in the home until destroyed; it wraps nothing any more, but it
and its bundles still open older backups of the data-key store.

### Restoring a lost KEK file

Write it again from its bundle: `smriti seal-key restore <bundle> <home>/tenant-keys/<tenant>/<kek
id>.key` (the passphrase on standard input or from `--passphrase-env`). Back up the whole home
(the data-key store above all) as you back up the index and the control log: **losing
`data-keys/` loses every sealed copy's key**, escrow or not; the escrow covers the KEKs only.

### Crypto-shredding

1. Remove the object everywhere (retention end, approval, and a person's decision to go on
   without copies out of reach). Copies that could not be reached stay listed as left.
2. Destroy the key, with approval:

   ```sh
   smriti seal-key shred --object <id> --approve
   smriti seal-key shred --tenant office-2 --escrow /media/escrow/office-2-1.escrow \
       --escrow /media/escrow/office-2-2.escrow --approve
   ```

   Without `--approve` nothing is destroyed (exit 2). Refused (exit 22) while the archive still
   holds the object or any of the tenant's (`object_still_held`), and always for the archive's
   own key (`archive_key_kept`: it seals the bookkeeping).
3. Issue the certificates (`POST /v1/certificates/issue`). A certificate issued after the
   destruction names the key (`keys_destroyed`: data key or tenant key, id, moment), and the
   API shows each left copy as "left, keys destroyed". Issue after shredding: a certificate
   already issued is never changed.

Destroying a tenant's KEKs is the strong form: every wrapped data key of the tenant, in the
home and in any backup of it, is then useless. Destroying one object's data key removes its
entry from the home; a backup of the home taken before still holds it wrapped under a live KEK,
so keep backups of `data-keys/` under the same retention, or shred the tenant. Every escrow
bundle of a destroyed KEK must be destroyed too: name those at hand with `--escrow`, and
destroy offline copies by hand. Overwriting files is best effort on flash and copy-on-write
file systems.

## Not built yet

- HTTPS in the S3 client: it stays `http://` to this host only, with a TLS terminator in front
  of a remote store. A TLS client would bring a large new dependency tree (`rustls` with `ring`
  or `aws-lc-rs`, roots and their licences), which this crate's few-dependency rule does not
  take for one place kind.
- Sealed removable volumes: a removable volume cannot be sealed yet (refused at load).
- A replicated data-key store: the home's `data-keys/` must be backed up by the host.
- Rewriting format-1 copies in format 2 in place (they are replaced by repairs only).
- A KMS or HSM implementation of `KeyWrapping` (the trait is the seam).
