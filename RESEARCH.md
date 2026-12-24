# Symlab Smriti: research

Smriti keeps files safe for decades across places that each fail: a server folder, a small NAS, an object store, a disk
in a drawer. This page says what we take from existing work, what is ours, and what we rejected. The full notes, with
every source, are in [research/prior-art.md](research/prior-art.md) (existing systems and numbers),
[research/novelty.md](research/novelty.md) (the six candidate ideas, checked) and
[research/adoption.md](research/adoption.md) (the first user's tree, in neutral words).

## What we take

| From | What | For guarantee |
|---|---|---|
| restic, casync, git-annex | Write-once objects named by content; derived versions are new objects linked to their origin | 3 |
| restic | Publish a reference only after its target is durable, read in reverse order; works on object stores that cannot rename | 2, 9 |
| ALICE (OSDI 2014), fsync(2) | Temp file → fsync → no-replace rename or link → fsync the directory → read back → journal append → receipt | 2, 9 |
| fsync failure study (ATC 2020) | After an fsync error the content is unknown: never retry and trust, rewrite from the source | 2, 9 |
| borg, ALICE, TigerBeetle | A journal of records with length, checksum and commit, recovery stopping at the first bad record, each record holding the previous record's hash | 7, 9 |
| borg, restic, casync | The index is a cache, rebuilt from files, manifests and journal with a canonical encoding, so the rebuild is byte-identical | 6 |
| git-annex | A UUID written on every place, so a drawer disk is known by what it is, not where it is mounted | 1, 9 |
| git-annex `LOCKCONTENT`, `REMOVE-BEFORE` | Removal with held, time-bounded proof from the other places, failing if executed after its deadline | 5 |
| BagIt, Ceph, Tahoe-LAFS | Two levels of checking (listed, then read and hashed), then repair; named states | 1 |
| restic, Ceph, ZFS | A deterministic rotating scrub with a hard maximum interval, resumable, with repair ahead of routine checks | 8 |
| TigerBeetle VOPR | A seeded simulator with sticky faults, torn and misdirected writes, and a fault atlas that keeps the survivable set intact, so every broken invariant is a real bug | all |
| OCFL, BagIt | Declaration files and a human-readable spec in every store; OCFL's hashed folder layout for objects | 6 |
| Cassandra's lesson | Removal records are permanent: a drawer disk can come back after a year | 1, 7 |
| TigerBeetle | Fixed memory budgets set at start; backpressure, never growth | 10 |

## What we adapt

- **Failure domains** as a typed tree (CRUSH), but declared by a person: site / device / volume. Copies count as
  distinct nodes at the policy's level among copies checked recently. A striped volume, a reflink or a second copy on
  one disk is one node.
- **Trust as freshness** (git-annex trust levels): a copy counts only if checked within its place's maximum age. A
  place with a fresh error is untrusted until a clean full check, since errors cluster: after one, the chance of
  another the next month is about 30 %, against 2 % (FAST 2008, 2016).
- **The location log** (git-annex) becomes a hash-chained journal merged by logical clock and place id, never by wall
  clock. Conflicting facts stay conflicts for a person.
- **OCFL inventory** becomes a small manifest per object plus the shared journal, so no growing file is rewritten.
- **Bao/BLAKE3 outboard trees** for range checks and pinpoint repair of large objects, beside a whole-file SHA-256 that
  plain tools can check.
- **PAR2-style parity** as an optional addition on media that are alone for long times (the drawer disk). It lowers
  the damage rate; it never counts as a copy.
- **Group commit**, so fsync costs (about 66 ms on a USB disk, 17–25 ms on a hard disk) are paid per batch, with
  receipts given per batch and never early.
- **Object store capability probing**: conditional create (`If-None-Match: *`), versioning, object lock; the strongest
  safe protocol available is chosen and recorded.
- **LOCKSS-style tie-break**: on a mismatch, compare every copy and the stored digests; two of three agreeing decide,
  otherwise a person.

## What is ours (checked: no source found doing the same)

| Idea | Verdict | What is new in our version |
|---|---|---|
| Comparing two places over a bad line | keep: known methods, done well | Rateless IBLT (SIGCOMM 2024) over (id, state) pairs: 10 differences among a million objects in about 0.3 KB, against about 10 KB for a Merkle walk and 8 MB for a list. Ours: resuming a comparison pinned to a snapshot root, and signed index files at places that run no code |
| Loss risk as a number | keep as a display; planning by it deferred | One number per object from place failure rates, shared domains (as common shocks) and time since the last check, in "nines" and expected bytes lost per year; shown, not steering. Closest prior art: Storj's repair score and the EuroSys 2006 model. Three US patents cover repair priority by loss risk (9,075,773; 9,305,666; 10,055,317), and the first user is commercial: so repairs follow a plain rule (fewest valid copies, then oldest check), and a risk-driven planner stays out until a lawyer has looked |
| Self-healing offline disks | keep: known | Reed-Solomon parity per pack, applied when a disk is attached, counted as a lower damage rate, never a copy |
| Views without double space | keep: known | Reflink only, refusing rather than copying; views are rebuildable and never count as a copy. Hard links are out: an edit through the view would change the original |
| Restore drill as a function | keep: known | A reproducible drill from a seed, rebuilt elsewhere from the archive and the recovery kit alone, signed in minisign format so the standalone tool can check it decades later |
| Simulated decades | keep: known (VOPR, FoundationDB) | The decade time scale and a fault list built around people, clocks, restores of old disks and lost accounts, besides disks and power |

No idea was dropped. Novelty claims mean only that no source was found; no deep patent search was made.

## What we rejected

- **Chunked pack files as the main format** (restic, borg, casync): a file could not be opened from the drawer disk
  without the tool, one file's fate would depend on shared packs, and compaction would rewrite stored data.
- **Any rewrite of stored files** (compaction, repacking). Space comes back only by removing whole objects, with proof.
- **Repair that drops records** (`borg check --repair`). Repair only adds facts.
- **One mandatory encryption key.** Over decades, losing the key is the largest risk. Encryption, if wanted, is per
  place, with escrow written down.
- **Wall-clock merges.** Clocks on a NAS and an offline disk cannot be trusted.
- **Erasure coding across places** (Tahoe-LAFS): with two to four places it adds complexity, and no place holds a
  readable file.
- **Removal by lease or timeout.** Nothing goes for lack of renewal.
- **Trusting a read-back from the page cache as proof of the medium.** The receipt's read-back checks the write path;
  the first scheduled scrub checks the medium, and the receipt says which it was.
- **Counting reflinks, snapshots, `copies=2` or mirrors inside one box as extra copies.**
- **Random sampling as the only scrub**: it gives no maximum interval.

## Numbers the design uses

| Quantity | Value | Source |
|---|---|---|
| Whole-disk failure | 1.3–1.6 % a year (large 2024 dataset), 2–4 % and up to 13 % (FAST 2007); plan on 3–5 % for cheap disks | prior-art §8 |
| Latent sector errors | 3.45 % of 1.53 million disks within 32 months; over 80 % of those with fewer than 50 bad sectors | prior-art §8 |
| Silent corruption | 0.86 % of consumer disks, 0.065 % of enterprise disks | prior-art §8 |
| Flash | 20–63 % of drives with an uncorrectable read within 4 years | prior-art §8 |
| Check intervals (defaults) | 30 days server and NAS, 90 days object store, the drawer disk on every attachment and at most 6–12 months apart | prior-art §8 |
| fsync | USB disk ~66 ms; 7200 rpm 17–25 ms; consumer SSD 0.5–10 ms; SD/eMMC unmeasured (assumed 10–100 ms with stalls: a probe command measures each place) | prior-art §8 |

## Not yet proven

- fsync and read-back costs on SD cards and eMMC: to be measured on the target ARM box.
- SHA-256 alone, or SHA-256 plus BLAKE3: to be measured on the same box.
- The rateless IBLT crates in Rust are young; we write our own against the 353-line reference and fuzz it.
- Some cited pages (SnapRAID manual, Par3, parts of the Ceph and Tahoe-LAFS docs) were not reopened during the check.
