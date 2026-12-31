# Encryption at rest: per-object keys, tenants, escrow and crypto-shredding

A sealed place holds **ciphertext only**. Each object is sealed with its own random data key;
data keys are wrapped by their tenant's key-encryption key (KEK); KEKs live in Smriti's home,
each escrowed offline under a passphrase kept apart. No key is ever written to a place in clear,
and no KEK at all. Wrapped data keys are kept in the home and, as a safeguard against losing
the home, on a key shelf at every online place. Object identity is unchanged: the SHA-256 of the plain bytes.

Requirements: REQ-SEAL-001..009, REQ-ENGINE-013..027, REQ-CLI-017..019, REQ-API-027
([requirements.md](requirements.md)). Public signatures of the store's sealing are in
[places.md](places.md#sealing-smriti_store).

## Keys

| Key | What it is | Where it lives |
|---|---|---|
| Data key | 32 random bytes, one per object (all its files, at every place), and one for the archive's bookkeeping (journal records, decisions, declarations, the volume log, drill records) | Wrapped only: the home's `data-keys/` (primary), and the key shelf of every online place |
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

## The key shelves (at the places)

The home's store is the primary; every data key is also kept, wrapped, on the **key shelf** of
each online place (attached, not a removable volume; folder, sealed folder and S3 places
alike), so losing the home is not losing the keys.

```text
keys/<data key id hex>/<kek id hex>        one item per data key and KEK, create-only
  smriti-key-shelf 1
  id <32 hex>
  kek <16 hex>
  wrapped <80 hex: AES-KW of the data key under the KEK>
  description <hex: AES-256-GCM of "tenant ..\nowner ..\ncreated ..\n" under
               HKDF-SHA256(data key, info "smriti-key-shelf description\n" ‖ kek), zero nonce,
               the KEK id as associated data>
```

- Items are written by the place's own safe write (temporary file, flush, rename without
  replacing, read back), not through the seal: they must open with a KEK alone. A shelf holds
  only ciphertext: the wrapped key, and a description that opens only once the KEK unwraps the
  key (each description key seals one text, so the zero nonce never seals two).
- When: an object's key is shelved at every attached place when a sealed copy is written (once
  per place and run), the bookkeeping's key at opening. `Engine::reshelve` (`smriti seal-key
  shelve`, run by `tenant rewrap` too) writes every key under its current KEK, takes items under
  older KEKs off, and takes every destroyed key off the shelves in reach. Run it after adding a
  place.
- The native layout's listing and views ignore `keys/` (it is not an object folder).
- **A returning place** is cleaned before it serves anything: when a place is attached (at
  opening too), every destroyed data key the ledger says was left on its shelf is taken off
  first and `key-copy-removed` is recorded; if that fails, the place is not attached.
- **Every place that ever held a shelf** is recorded in the ledger (`places-tracked` once, then
  `shelf-place <place>` the first time a shelf is written there), and the home records the
  place of every sealed copy written (`data-keys/copies/`). So a place later taken out of the
  configuration (a disk kept in a cupboard as a cold copy) is still known.

## Recovering a lost home

With one KEK's escrow bundle (and its passphrase) and **any one surviving place**,
`recover_tenant` (`smriti seal-key recover <tenant> <bundle>`) writes the KEK file again,
records it as created and escrowed if the ledger does not know it, and writes back every data
key on that place's shelf wrapped under that KEK whose description names the tenant. Run it
once per tenant (archive first) and per KEK still in use; it is safe to run again and never
brings back a key the ledger records as destroyed. The engine then opens from the places'
journals and reads every sealed copy. Tested: the whole home deleted, recovered from one place,
every copy read back byte for byte (REQ-ENGINE-025).

## The key ledger (in the home)

`seal-keys.ledger`, never at a place. One checksummed, numbered line per event:

```text
<seq> <ms> tenant-key-created <tenant> <kek id>
<seq> <ms> escrowed <kek id> <bundle sha256>
<seq> <ms> rewrapped <tenant> <from kek> <to kek> <count>
<seq> <ms> retired <kek id>
<seq> <ms> tenant-key-destroyed <tenant> <kek id>
<seq> <ms> data-key-destroyed <data key id> <object>
<seq> <ms> key-copy-left <data key id> <place>
<seq> <ms> key-copy-removed <data key id> <place>
<seq> <ms> key-copy-unconfigured <data key id> <place>
<seq> <ms> copy-unconfigured <data key id> <place>
<seq> <ms> configured-only <data key id>
<seq> <ms> places-tracked
<seq> <ms> shelf-place <place>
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

### A lost home

```sh
smriti seal-key recover archive /media/escrow/archive-2.escrow --passphrase-env SMRITI_ESCROW
smriti seal-key recover office-2 /media/escrow/office-2-2.escrow --passphrase-env SMRITI_ESCROW
smriti check
smriti seal-key shelve
```

Any one place that answers is enough. A lost KEK file alone is written again from its bundle
by `smriti seal-key restore <bundle> <home>/tenant-keys/<tenant>/<kek id>.key`.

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
   API shows each left copy as "left, keys destroyed", and each shelf it could not reach as
   "key copy left at <place>" (with "removed when it came back" once the place returned).
   A place no longer configured that once held a shelf or a sealed copy is named "key copy
   may be left at <place>, no longer configured" or "copy may be left at <place>, no longer
   configured". When the home's record of places began after the data key was made, the
   certificate says it "covers configured places only". Issue after shredding: a certificate
   already issued is never changed.

**The trade-off, plainly.** Shelves let the data keys survive the loss of the home, and so they
weaken per-object shredding. Destroying an object's data key takes it off the home and off every
shelf in reach, but a place out of reach (a bucket that does not answer, a place set away) keeps
a wrapped copy under a KEK that still lives: anyone holding that place and the tenant's KEK (or
its escrow bundle and passphrase) can still open the object's copies there. The certificate
names each such place ("key copy left at <place>"), and the engine takes the copy off by itself
when the place comes back, before it serves a read. A place taken out of the configuration
never comes back to the engine: it is named as "key copy may be left", and only destroying the
tenant's KEKs, or the disk, settles it. The same holds for backups of the home or of a place taken
before the shredding. **Destroying a tenant's KEKs is the strong form**: every wrapped copy of
every data key of the tenant, in the home, on every shelf and in every backup, is then useless.
Every escrow bundle of a destroyed KEK must be destroyed too: name those at hand with
`--escrow`, and destroy offline copies by hand. Overwriting files is best effort on flash and
copy-on-write file systems.

## Not built yet

- HTTPS in the S3 client: it stays `http://` to this host only, with a TLS terminator in front
  of a remote store. A TLS client would bring a large new dependency tree (`rustls` with `ring`
  or `aws-lc-rs`, roots and their licences), which this crate's few-dependency rule does not
  take for one place kind.
- Sealed removable volumes: a removable volume cannot be sealed yet (refused at load).
- Rewriting format-1 copies in format 2 in place (they are replaced by repairs only).
- A KMS or HSM implementation of `KeyWrapping` (the trait is the seam).
