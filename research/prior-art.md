# Prior art for Symlab Smriti

Research notes, December 2026. For each system: what it is, what to take, what it misses for our guarantees, and its sources. Numbers for design come after the systems. The last section lists decisions to consider.

How to read the claims: everything here was checked against the linked primary source, except where a line says *(from knowledge, not re-checked)*. Treat those as leads to confirm before relying on them.

Our guarantees, as short names used below:
**G1** no silent loss · **G2** accepted means durable · **G3** the original is never replaced · **G4** copies counted by failure domain · **G5** removal needs proof · **G6** the files are enough · **G7** history survives a restore · **G8** no starvation · **G9** every stop survivable · **G10** bounded (1 GB ARM, aim < 64 MB).

---

## 1. Formats on disk

### OCFL 1.1 (Oxford Common File Layout)

**What it is.** A specification for laying out versioned digital objects on any file or object store so they can be understood decades later without the software that wrote them.

**Take:**
- **Self-describing declaration files.** The object root holds `0=ocfl_object_1.1` containing `ocfl_object_1.1\n`, and the storage root holds `0=ocfl_1.1`. A person with `ls` can tell what the directory is. We should have `0=smriti_store_1` and similar, with a short human-readable spec file in every store (OCFL suggests including the spec text in the root).
- **Inventory model.** `inventory.json` has `id`, `type`, `digestAlgorithm` (sha512 SHOULD, sha256 allowed), `head`, `manifest` (digest → content paths), `versions` (each with `created`, `state` mapping digest → logical paths, optional `message` and `user`), and an optional `fixity` block (extra algorithms, digest → content paths). This separates *content paths* (where bytes physically are) from *logical paths* (what the user called them). Our objects should work the same way: identity = digest, names are metadata.
- **Sidecar written last.** `inventory.json.sha512` contains `DIGEST inventory.json`. It is written after the inventory, so a torn inventory is detectable. Use the same "checksum file is the commit point" pattern.
- **Immutable versions with forward deltas.** `v1/`, `v2/`, … are never modified once written. A new version stores only new content and refers to old content by digest. This matches G3 directly.
- **Every version carries a full copy of the inventory.** The root inventory MUST equal the one in the newest version directory. This gives redundancy for the metadata itself and is a precedent for G7 (history travels with the copy).
- **Strict validation.** The spec forbids unknown keys and unknown files in the object root, and publishes numbered validation codes (E001…, W001…). A strict validator with stable error codes is worth copying.
- **Storage layout as a declared extension.** `ocfl_layout.json` names the layout. Extension 0004 (hashed n-tuple) maps an id to `3c0/ff4/240/<full digest>` using sha256, tupleSize 3, numberOfTuples 3. This keeps directories small (≤ 4096 entries per level) on FAT/exFAT drawer disks and NAS shares. Take this layout for our content store.
- **Mutable head (extension 0005).** Staging happens under `extensions/0005-mutable-head/head/` with revision marker files `r1`, `r2` (create-exclusive marker = lock-free concurrency check). It saves a copy of the root sidecar and compares it before commit to detect conflicts. Commit = move `head/` to `vN`, write root inventory, then copy it into `vN`. This is a tested recipe for staging, then atomic publish.

**Misses for us:**
- No notion of copies in several places, failure domains, verification time, or removal proof (G1, G4, G5). OCFL describes one object in one place.
- Fixity is recorded but not *when it was last checked or by whom*. We need a verification log.
- The inventory is rewritten whole at each version. Fine for small objects, but a journal with millions of entries needs an append-only structure.
- The JSON inventory per object costs space and inodes for millions of small files.
- Removal is out of scope. OCFL has no way to record "removed by decision".

Sources: https://ocfl.io/1.1/spec/ · https://ocfl.github.io/extensions/0004-hashed-n-tuple-storage-layout.html · https://ocfl.github.io/extensions/0005-mutable-head.html · validation codes: https://ocfl.io/1.1/spec/validation-codes.html

### BagIt (RFC 8493)

**What it is.** A minimal packaging convention: a directory with `bagit.txt`, a `data/` payload folder, and checksum manifests. It is widely used for transfer between archives.

**Take:**
- **`bagit.txt`** is exactly two lines, `BagIt-Version: 1.0` and `Tag-File-Character-Encoding: UTF-8`, UTF-8 with no BOM.
- **Manifest line format** is `<checksum> <path>`, with `/` separators. Only CR, LF and `%` are percent-encoded in paths. "Every payload manifest MUST list every payload file name exactly once." This is a good plain-text manifest format that `sha512sum -c` can almost read.
- **`tagmanifest-<alg>.txt`** checksums the manifests themselves, so the metadata is also checked.
- **Complete vs valid.** *Complete* means all listed files are present and all present files are listed. *Valid* means complete and every checksum verified. This two-level check maps to a cheap presence check and an expensive read check (see Ceph scrub and deep scrub below).
- **`Payload-Oxum: <bytes>.<count>`** is a fast incompleteness check, explicitly "only an optimization". It is a cheap first test for a drawer disk.
- **Algorithm upgrade in place.** You add `manifest-sha512.txt` next to an older one. We need the same: allow several digest algorithms per object, so we can migrate over decades.
- **`fetch.txt` ("holey bags").** A bag can list files to fetch from URLs, and every fetched file must still appear in the manifests. This is a precedent for a manifest that describes content not yet present locally.

**Misses for us:** no versions, no history, no copies, no removal, and no crash rules for writing a bag. It is a transfer format, not a store. **Use it as an export format**: "give me a bag of this collection" is a cheap way to make the files readable with no Smriti software at all.

Source: https://www.rfc-editor.org/rfc/rfc8493.html

---

## 2. Backup repositories

### restic

**What it is.** A deduplicating, encrypted backup tool whose repository works on any dumb store (local folder, SFTP, S3).

**Take:**
- **Write-once, content-named files.** "All files in a repository are only written once and never modified afterwards." Each file is named by the SHA-256 of its contents, so `sha256sum` can check it with no restic. This is the single best property for G6 and for object stores that cannot rename.
- **Ordered writes give consistency without transactions.** The write order is packs → index → snapshots, and readers read in reverse. A snapshot is only written after everything it references exists. This is the core lock-free invariant: *never publish a reference before its target is durable.* Use the same rule for every copy location.
- **Pack format with the header at the end.** `Blob1 || … || BlobN || EncryptedHeader || Header_Length(uint32 LE)`. Blobs can be streamed, and the header alone describes the pack. Indexes can be rebuilt by reading only pack headers. This is a precedent for G6: the index is a cache.
- **Index files supersede, not overwrite.** A new index carries a `supersedes` list naming the index files it replaces. Old files are deleted only later. Use the same pattern for our own index snapshots.
- **Prune ordering.** Prune writes repacked packs first, rewrites the index, deletes obsolete index files, and only then deletes old packs. The docs say "a repository remains usable no matter at which point the command is interrupted". It also has the rule "a pack must be removed from its index before the pack file is deleted".
- **Free-space guards.** `--max-repack-size` and `--max-unused` exist because prune needs scratch space. When the disk is full, the recommended fix is `--max-repack-size 0`. Lesson for G9: every cleanup operation must be able to make progress with zero free space, or refuse cleanly.
- **Partial deep checks.** `check --read-data-subset n/t` splits packs into t groups and checks group n, so running `1/5`…`5/5` covers everything. The random `x%` mode is documented as *not* guaranteed to cover everything. Take the deterministic `n/t` rotation for scheduled scrubs (G8: every object verified within a bounded time).
- **Locks are files with a staleness rule.** One exclusive lock, or any number of shared locks. A lock older than 30 minutes is stale, with a PID check on the same host. Only removal needs the exclusive lock.

**Misses for us:**
- One repository is one place. Copying between repositories (`restic copy`) gives no accounting of copies per failure domain (G4) and no removal proof (G5).
- Prune decides what to delete by reachability from snapshots. Forgetting a snapshot is removal with no approval record (G5) and no tombstone history (G1).
- There is no history journal. Snapshot deletion is a file deletion and leaves no trace (G7).
- Encryption means "the files are enough" only with the key. Losing the key loses everything (a risk for a decades-long horizon).
- Chunked packs mean a user cannot open a file directly from the drawer disk without the tool. For our purpose, plain whole files are probably better (see Take/Adapt/Reject).
- Memory: the in-memory index grows with the blob count. It is a known pain point on small machines.

Sources: https://restic.readthedocs.io/en/latest/100_references.html · https://restic.readthedocs.io/en/latest/045_working_with_repos.html · https://restic.readthedocs.io/en/latest/060_forget.html

### Borg

**What it is.** A deduplicating backup tool with a log-structured, transactional key-value repository.

**Take:**
- **Log-structured segments.** Each entry is `CRC32 | size | tag | key | data`, with tag PUT, DELETE or COMMIT. On open, "any PUT or DELETE operations not followed by a COMMIT tag are discarded". This is the classic journal recovery rule we need for our own journal (G9): a torn tail is ignored up to the last valid COMMIT.
- **The transaction ID is the segment number holding the COMMIT.** It is monotonic, simple, and survives a rebuild.
- **The index and hints are derived and rebuildable.** "If the index or hints are corrupted, they are re-generated automatically" by replaying segments. Index files carry an XXH64 checksum, and a mismatch triggers a rebuild. This is a direct precedent for G6.
- **Content-defined chunking parameters.** buzhash with `CHUNK_MIN_EXP=19` (512 KiB), `CHUNK_MAX_EXP=23` (8 MiB), `HASH_MASK_BITS=21` (about 2 MiB target), window 4095. These are useful defaults if we ever chunk large files.
- **The chunk ID is a keyed MAC (HMAC-SHA256) of the plaintext**, to prevent fingerprinting. For an unencrypted preservation store, a plain hash is better, because anyone must be able to verify it.

**Misses for us:**
- Compaction *rewrites* segments and deletes old ones. That is safe in borg's single-place model, but it means the files on disk are not stable. Every compaction must be re-copied to every place, which is bad for a drawer disk and for object stores.
- `check --repair` can discard damaged data to restore consistency. That is silent loss by design unless logged elsewhere (G1). Our repair must never drop an accounting record; it can only mark the object damaged or missing.
- It is single-writer, single-place, with no failure-domain counting.

Source: https://borgbackup.readthedocs.io/en/stable/internals/data-structures.html

### casync

**What it is.** A tool for distributing file-system images as content-addressed chunks plus an index.

**Take:**
- **Store and index separation.** A `.castr` chunk store holds compressed chunks named by SHA-256. `.caidx` (file tree) and `.caibx` (block image) indexes list chunk hashes and sizes in order. Any HTTP server or folder can be a chunk store.
- **A deterministic serialization (catar).** "Emphasis is placed on making all invocations reproducible, well-defined and strictly deterministic." The same tree gives the same bytes and the same hash. This matters for G6: rebuilding our index from files must give a *byte-identical* result, which requires canonical encoding (sorted keys, fixed number formats, no timestamps of the rebuild itself).
- **The metadata set is recorded in the stream**, so a reader knows what was and was not captured (ownership, xattrs, ACLs, and so on). Smriti should record which file metadata it preserves per object.
- **Seeding.** Use any local file or tree that might already contain chunks before fetching from far away, with reflinks where available. This is a good model for restore and repair: check the local copy first, then the NAS, then the object store.
- The default average chunk is 64 KiB, with buzhash.

**Misses for us:** a distribution tool with no notion of retention, copies, verification history or removal.

Source: https://0pointer.net/blog/casync-a-tool-for-distributing-file-system-images.html

---

## 3. Multi-place file managers

### git-annex (closest prior art)

**What it is.** It tracks large files across many repositories (disks, servers, cloud "special remotes"), keeps a per-file log of where content is, and refuses to drop content unless enough copies are known to exist elsewhere.

**Take:**
- **The location log is an append-only, mergeable text log.** One file per key on a separate `git-annex` branch. Each line is `<timestamp>s <status> <repo-uuid>`, with status `1` present, `0` absent, or `X` dead. For example: `1287290776.765152s 1 e605dca6-446a-11e0-8b2a-002170d25c55`. Files merge by concatenation, and the newest timestamp per UUID wins. Removed metadata values are kept as `-` entries, so an old line cannot bring back an unset value after a merge. This is very close to what we need for G1 and G7: a log every copy carries, mergeable after a partition, never losing a fact. **Concern:** last-writer-wins by wall-clock time is risky across machines with bad clocks (a NAS or drawer disk with no RTC). Use logical clocks or a hash-chained journal plus deterministic merge instead.
- **Repositories have UUIDs.** Each place gets a stable identity independent of its mount path. That is essential for "vanished mount" (G9): the drawer disk is recognized by the UUID written on it, not by `/media/sdb1`.
- **Trust levels.** `trusted` (believe the log without checking), `semitrusted` (default: "When removing content, it will directly check that other repositories have enough copies"), `untrusted` ("not trusted to retain data at all", so it does not count) and `dead` (treated as nonexistent). For us this maps onto *verification freshness*: a copy counts only if it was verified recently, and a place can be marked not counting (for example a USB stick).
- **numcopies and mincopies.** numcopies (default 1) is the target. mincopies is the floor that must hold even in special cases. Before a drop, "it first verifies that the number of copies can be satisfied among all the other repositories that have a copy of the file", counting only the *other* repositories. `fsck` refuses `--numcopies=0` "as that can cause data loss".
- **Drop needs proof, with locking.** The P2P protocol has `LOCKCONTENT Key` (the remote promises not to remove that content). If the connection breaks, "the content will remain locked for at least 10 minutes from when the server sent SUCCESS". Protocol v3 adds `REMOVE-BEFORE <timestamp> Key`, which fails if received after the timestamp, plus `GETTIMESTAMP` (monotonic clock). This prevents a race where two places each drop their copy believing the other still holds one. **This is the most important idea for G5**: proof of other copies must be *held* (locked) or *time-bounded* during the removal, not just observed in the past.
- **Incremental fsck.** `fsck --incremental` starts a pass, `--more` resumes, and `--incremental-schedule 30d --time-limit 1h` runs a nightly bounded slice. Files with known problems are rechecked on resume. This is a bounded, resumable scrub (G8, G9).
- **Required content and preferred content.** "Content that is required to be stored in the repository will not be dropped even if enough copies exist elsewhere." This lets a user pin things to a place.

**Misses for us:**
- **No failure-domain grouping.** Two repositories on the same physical box count as two copies (G4). Trust is per repository, not per domain.
- Special remotes without locking (most cloud stores) weaken the drop guarantee. The docs say numcopies can be violated by concurrent drops there, with mincopies as a fallback.
- The location log records *where* content is, not *when it was last verified* there. Verification freshness is not part of the drop decision.
- `--force`, `--all` and `--unused` bypass checks. A user command can remove data with no recorded approval (G5).
- It depends on git for storage, merge and history. Recovering from the files alone requires git, and the repository grows without bound.
- Timestamps come from wall clocks.

Sources: https://git-annex.branchable.com/internals/ · https://git-annex.branchable.com/git-annex-numcopies/ · https://git-annex.branchable.com/trust/ · https://git-annex.branchable.com/git-annex-drop/ · https://git-annex.branchable.com/git-annex-fsck/ · https://git-annex.branchable.com/design/p2p_protocol/

### Tahoe-LAFS

**What it is.** A secure distributed store that erasure-codes each file into N shares on N servers, any k of which can rebuild it.

**Take:**
- **k-of-N with a placement threshold.** The defaults are 3-of-10 with "servers of happiness" = 7: an upload succeeds only if shares land on enough *distinct* servers. This is a direct precedent for G4: success depends on spread, not on the raw count.
- **Three levels of health check.** The *Checker* "simply asks storage servers which shares they have" (cheap, trusts the server). The *Verifier* "downloads and cryptographically verifies every bit of every share" (expensive). The *Repairer* rebuilds a full set when a file falls below a threshold. Smriti should name these three levels explicitly: listed, verified, repaired.
- **The verify capability is weaker than read.** Something can verify integrity without being able to read the content. That is useful if the object store is untrusted.
- **Leases.** A share is kept while some client holds a lease, and garbage collection is off by default. The lesson: deletion by *absence of renewal* is dangerous. Tahoe defaults to never collecting.

**Misses for us:** a server grid assumption, mutable-file weaknesses (the happiness check only applies to immutable uploads), no history, and no human-approved removal. Erasure coding across our 4 heterogeneous places adds complexity with little gain, since we have too few places for k-of-N to beat whole copies (see Adapt).

Source: https://tahoe-lafs.readthedocs.io/en/latest/architecture.html

### LOCKSS

**What it is.** A peer-to-peer library preservation system. Peers holding the same content run sampled, rate-limited polls: each peer hashes its copy, compares votes, and repairs from peers that agree when it loses a poll.

**Take:**
- **Integrity by comparing independent copies, not by trusting one stored checksum.** If a stored digest and a copy are both damaged, a vote among copies still finds the truth. For us: when a checksum mismatches, compare against the other places before declaring which side is damaged. The digest in the manifest could itself be the corrupt part.
- **Rate limiting as a safety property.** A peer sets the rate of polls it accepts according to the rate it sends. The cost is that "a peer may take several inter-poll intervals to recover" from a disaster. Slow, steady, bounded work is a deliberate design choice. It matches G8 and G10: a fixed verification budget per day, never a burst.
- **Assume an adversary and rot together.** The design treats slow undetected damage and malicious peers in one model.

**Misses for us:** it needs many peers (dozens) for voting. We have 2–4 places, so majority voting degenerates. Use it only as a tie-break rule ("two of three agree").

Sources: "Preserving Peer Replicas By Rate-Limited Sampled Voting", SOSP 2003: https://www.cs.rochester.edu/meetings/sosp2003/papers/p140-maniatis.pdf · arXiv version: https://arxiv.org/abs/cs/0303026 · TOCS 2005 extended version (ACM TOCS 23(1)) · attrition defenses: https://static.usenix.org/event/usenix05/tech/general/full_papers/giuli/giuli.pdf

---

## 4. Large storage systems

### Ceph: scrub, deep scrub, CRUSH failure domains

**What it is.** A distributed object store. Scrubbing checks replicas for agreement. CRUSH is the deterministic placement function.

**Take:**
- **Two scrub levels with explicit intervals.** A *scrub* compares object metadata (size, attributes) across replicas. A *deep scrub* reads data and checks checksums. The defaults are `osd_scrub_min_interval` 1 day, `osd_scrub_max_interval` 7 days, and `osd_deep_scrub_interval` 7 days. Work is chunked (`osd_scrub_chunk_min` 5, `osd_scrub_chunk_max` 15 objects), with optional sleep between chunks, a load threshold (10.0), and an hour window. **The max interval is a hard deadline that overrides load limits**, so every placement group is scrubbed at least once per max interval. This is exactly the shape of a bounded-wait guarantee (G8).
- **Failure domains are a tree with typed levels.** In the CRUSH paper the levels are shelf, cabinet and row, and in Ceph they are osd → host → chassis → rack → row → room → datacenter → root. Rules say how many replicas to pick at which level: `take root; select(1,row); select(3,cabinet); select(1,disk); emit` places 3 replicas in 3 cabinets of one row. The paper says CRUSH "can separate object replicas across different failure domains" and names "physical proximity, a shared power source, and a shared network" as typical causes of correlated failure. **Take the typed tree for G4**: each place has a path such as `site:home / device:nas1 / volume:raid0` and the count of copies = number of distinct nodes at the chosen level. Two copies on one striped NAS share `device:nas1`, so they count as one.
- **Separation across and containment within.** One rule can both spread and constrain, for example "one copy off-site, two on-site on different devices".

**Misses for us:** placement is automatic and pseudo-random over many homogeneous devices. We have few, named, heterogeneous places chosen by a human, and a drawer disk is offline most of the time. Scrub repairs by majority or primary, and its history lives in cluster logs, not with the data.

Sources: https://docs.ceph.com/en/latest/rados/configuration/osd-config-ref/ · https://docs.ceph.com/en/latest/rados/operations/crush-map/ · "CRUSH: Controlled, Scalable, Decentralized Placement of Replicated Data", SC 2006: https://ceph.io/assets/pdfs/weil-crush-sc06.pdf

### ZFS: scrub and send/receive

**What it is.** A copy-on-write file system with a checksum in every block pointer (a Merkle tree over the pool), self-healing from redundancy, and a replication stream.

**Take:**
- **Scrub = read everything and check every block's checksum, repairing from mirror or raidz.** A scrub is pausable (`-p`), and its progress is "periodically synced to disk", so it survives reboot and resumes from a checkpoint. Error scrub (`-e`) rechecks only blocks with known errors. Resumable, checkpointed, prioritized rechecking of known-bad items is what we want (G8, G9).
- **Only one of scrub or resilver at a time; repair has priority.** That is a scheduling rule to copy: restoring a copy count beats routine verification.
- **The distribution ships weekly and monthly scrub timers.** The common practice is monthly for large pools (frequency is policy, not a spec rule).
- **send/receive.** `-i` and `-I` incremental streams between snapshots. `-w` raw sends data "exactly as it exists on disk" (still encrypted, checksums intact), so the receiver can neither read nor silently change it. Resumable receive (`receive -s`, then `send -t <receive_resume_token>`) survives an interrupted transfer. "The format of the stream is committed": long-term compatible.
- **Lesson on `copies=2`:** extra copies on one pool help against bad sectors but not against device or pool loss. They are one failure domain (G4).

**Misses for us:** ZFS works within one pool. send/receive needs ZFS on both ends (not a drawer exFAT disk, not S3). Its history is snapshots, not a decision journal. Destroying a snapshot needs no proof.

Sources: https://openzfs.github.io/openzfs-docs/man/master/8/zpool-scrub.8.html · https://openzfs.github.io/openzfs-docs/man/master/8/zfs-send.8.html

### Dynamo and Cassandra: Merkle anti-entropy

**What it is.** Replicas of a key range each build a Merkle tree (a hash tree over sorted keys). Comparing roots, then descending only into differing subtrees, finds divergence with little data transfer.

**Take:**
- **Merkle trees to compare two places cheaply.** For our case: build a tree over (object id → state digest) sorted by id, per place. Comparing the NAS and the object store means exchanging the root, then O(differences × log n) nodes. Listing a million-object S3 bucket is slow and costs money; comparing tree nodes stored as small objects is cheap.
- **Cassandra's lesson about deletion.** Repair must run within `gc_grace_seconds` (default 10 days). Otherwise "deleted data could reappear": a replica that missed a tombstone resurrects the object. Cassandra recommends repairing every node at least every 7 days. **For us:** removal records (tombstones) must *never* be garbage collected while any copy that might hold the object is unreconciled. Since a drawer disk can be offline for a year, our tombstones must be permanent (they live in the append-only journal anyway).
- **Incremental and full.** Incremental repair only checks data written since the last repair. Cassandra still recommends occasional full repairs "to catch issues like disk corruption or bugs". Same for us: incremental verification for new objects, plus full rotation.
- **Preview mode** (`--preview`) estimates what a repair would stream without doing it. A dry run for every repair or removal plan is worth having.
- **Dynamo** keeps one tree per key range held by a node *(from knowledge, not re-checked)*. A noted cost is that trees must be rebuilt when ranges change. Our place set changes rarely, so this is acceptable.

**Misses for us:** last-writer-wins merge with wall clocks (Cassandra), eventual consistency, no audit trail, and deletes that can be lost.

Sources: https://cassandra.apache.org/doc/latest/cassandra/managing/operating/repair.html · "Dynamo" paper, SOSP 2007: https://www.allthingsdistributed.com/files/amazon-dynamo-sosp2007.pdf

---

## 5. Deterministic simulation and storage fault models

### TigerBeetle VOPR and the simulated storage

**What it is.** TigerBeetle runs its real production code inside a deterministic simulator (VOPR). The clock, network and disk are replaced by seeded fakes. A seed plus a commit hash replays a bug exactly. "One minute of VOPR time is equivalent to days of real-world testing."

**Take (from `src/testing/storage.zig` and the safety docs):**
- **The simulated disk keeps a pristine copy and a separate fault bitset per sector.** A write fault marks the sector faulty and leaves the pristine bytes untouched. On read, a faulty sector gets one byte flipped at a position derived from the data, so that "read-retries don't resolve the corruption". The lesson for our simulator: **faults must be sticky**, otherwise retry loops look like they work.
- **Per-operation probabilities:** `read_fault_probability`, `write_fault_probability` (out of 100, only inside a "faulty area"), `write_misdirect_probability` (the write lands on the wrong sector: the intended target keeps old data and the wrong target gets new data), and `crash_fault_probability` (on crash, corrupt a random sector of each *pending* write, which models torn writes).
- **A fault atlas.** Faults are "distributed between replicas according to ClusterFaultAtlas, to ensure that at least one replica will have a valid copy to help others repair." This is the key to useful simulation: inject *only* faults the design claims to survive, so that every invariant failure is a real bug. For Smriti: the atlas guarantees that for each object, at least `policy.min_copies` failure domains stay intact. Then the check "no silent loss" must hold exactly, and liveness ("eventually repaired") can be checked too.
- **A latency model.** Each operation has a minimum and a mean latency in ticks, sampled as max(min, exponential(mean)), with completion when `ready_at` passes. This models slow SD cards and a USB disk that spins up.
- **Checkers.** Caught-up replica data files are designed to be "byte-for-byte identical". The equivalent for us is that the rebuilt index must be byte-identical to the live one (G6).
- **Fault model citations used by TigerBeetle**, also worth reading: the FAST 2008 storage-stack corruption study, a FAST 2020 SSD corruption study, the ATC 2020 fsync-failure study, the FAST 2018 protocol-aware recovery paper, and the Gray Failure paper.
- **Protocol-aware recovery.** A corrupted log entry is not treated like a missing one. Data is lost only if "a record would need to get corrupted on all replicas". For us: a damaged journal entry on one place is repaired from another place's copy of the chained journal, never truncated.
- **Static memory allocation.** All memory is allocated at startup, which "designs away memory fragmentation, out-of-memory errors". This fits G10: fix every queue and buffer size at startup and refuse new work instead of growing.

**Misses for us:** it models block-level storage under one owner. We also need faults at the *file-system and object-store* level: a directory entry not persisted after rename, ENOSPC mid-write, a mount that disappears and reappears with different content (a different disk in the drawer), S3 returning 412/409/503, eventual listing, clocks that jump, and a human who unplugs the disk during a copy. The VOPR's own TODO says crash faults are "simplistic".

Sources: https://github.com/tigerbeetle/tigerbeetle/blob/main/docs/internals/vopr.md · https://github.com/tigerbeetle/tigerbeetle/blob/main/src/testing/storage.zig · https://docs.tigerbeetle.com/concepts/safety/

---

## 6. Crash consistency on real file systems

### ALICE, "All File Systems Are Not Created Equal" (OSDI 2014)

**What it is.** A study of how real applications update files, and which crash states real Linux file systems (ext2, ext3, ext4, reiserfs, btrfs, xfs) can produce. It found 60 vulnerabilities in 11 applications.

**Take:**
- Persistence properties "vary widely among file systems, and even among different configurations of the same file system". Example: appends to file A persist before a later rename of B in ext3 ordered mode, but not in ext4 ordered mode. **Never rely on implicit ordering. Use explicit fsync barriers.**
- "Directory operations such as rename() and link() are seemingly atomic on all file systems that use techniques like journaling or copy-on-write". ext2 and btrfs "freely reorder directory operations", especially across directories.
- Appends are not atomic. A crash can leave the appended region full of garbage (a LevelDB bug). **Our journal must have a per-record checksum and length, and recovery must stop at the first bad record.**
- "For 7 of the 11 applications, durability guarantees users likely expect are not met, often due to directory operations not being flushed." Three of the five fixed bugs were a missing fsync of the parent directory after creating a file.
- Git's own object protocol (write temp, link into place, never modify) was still vulnerable because it relies on ordering between files.

**The safe write recipe for one new file** (G2), from this paper plus `fsync(2)`:
1. Create `tmp/<random>` with `O_CREAT|O_EXCL` (or `O_TMPFILE` on Linux), then write the data.
2. `fsync(file)`. If it fails, see the fsync failure rules below.
3. Rename or link to the final name with `renameat2(RENAME_NOREPLACE)` or `link()`, which never overwrites (G3).
4. `fsync(parent dir)`. Required: "Calling fsync() does not necessarily ensure that the entry in the directory containing the file has also reached disk... an explicit fsync() on a file descriptor for the directory is also needed."
5. Read back and verify the digest. Read-back after a write normally comes from the page cache, not the medium. To test the medium, open with `O_DIRECT` (alignment rules apply) or call `posix_fadvise(POSIX_FADV_DONTNEED)` after fsync, then re-read *(from knowledge, not re-checked; DONTNEED is advisory)*. Document honestly which one we do.
6. Only then write the journal record (append, fsync journal), and only then issue the receipt.

Sources: https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai · PDF: https://research.cs.wisc.edu/adsl/Publications/alice-osdi14.pdf · https://man7.org/linux/man-pages/man2/fsync.2.html

### fsync failure semantics ("Can Applications Recover from fsync Failures?", ATC 2020, and fsync(2))

**Take:**
- On ext4, XFS and Btrfs, after an fsync error the failed pages are **marked clean**. A retry of fsync can then "succeed" with the data never written. None of PostgreSQL, LMDB, LevelDB, SQLite or Redis handled this correctly.
- Since Linux 4.13, writeback errors are reported to all file descriptors open on the file at the time. An error can belong to a write made through another descriptor.
- **Rule for Smriti:** an fsync error means "this file's content is unknown". Never retry fsync and trust it. Discard the temp file, rewrite from the source (which we still hold, because the receipt was not issued), and mark the place suspect. In the pure state machine, `FsyncFailed` is an event that moves the item back to "not accepted", never forward.
- Use `fdatasync` for journal appends if the size change is covered: "a file size change does" count as needed metadata. Use full `fsync` for new files and directories.

Sources: https://www.usenix.org/conference/atc20/presentation/rebello · https://man7.org/linux/man-pages/man2/fsync.2.html

### Reflink (FICLONE / FICLONERANGE)

**What it is.** It makes a file share another file's extents. Later writes to either file are copy-on-write. It is supported where the file system has "reflink" (Btrfs, XFS with reflink=1; also bcachefs and OCFS2) *(the filesystem list is from knowledge; the man page names only Btrfs and XFS)*.

**Take:**
- It is a cheap "copy" for derived versions or staging within one volume. Cloning is atomic with respect to concurrent writes.
- It fails with `EXDEV` across mounts, and `EOPNOTSUPP`, `EINVAL` (alignment) and `EBADF` elsewhere, so a fallback to a real copy is required.
- **Warning for G4:** a reflinked "copy" shares the same physical blocks. Bit rot in a shared extent damages both. **A reflink is never a second copy.** It counts as the same failure domain *and* the same sectors. Use it only for staging, never to satisfy a copy count.
- A write to a shared region needs new space, so a later write can hit ENOSPC even on an "existing" file. `fallocate` can unshare in advance.

Source: https://man7.org/linux/man-pages/man2/ioctl_ficlone.2.html

### Object store write semantics (S3-compatible)

**Take:**
- **No rename on object stores**, so the restic pattern applies: content-named keys, write once, publish references after targets.
- **Conditional create:** `If-None-Match: *` on PutObject, CopyObject or CompleteMultipartUpload fails with `412 Precondition Failed` if the key exists. "If multiple conditional writes … occur for the same object name, the first write operation to finish succeeds". A concurrent delete can give `409 Conflict`. This gives "never overwrite" (G3) and an atomic create-once marker usable as a lock or claim on the object store.
- `If-Match: <etag>` gives compare-and-swap for a small pointer object, such as the head of the journal on the object store.
- Incomplete multipart uploads are invisible but billed. Clean them up with a lifecycle rule or with our own sweep.
- **Caveat:** "S3-compatible" servers differ. Conditional writes are recent (2024) and not universal. The engine must *probe* each store's abilities at registration (create-if-absent, read-after-write) and record them, falling back to weaker rules. The same applies to object versioning and Object Lock (WORM), which can make the object store an immutable copy against accidental or hostile deletion *(Object Lock from knowledge, not re-checked)*.

Source: https://docs.aws.amazon.com/AmazonS3/latest/userguide/conditional-writes.html

---

## 7. Verification and repair codes

### BLAKE3 and Bao (verified streaming)

**What it is.** BLAKE3 is a fast hash that is internally a binary Merkle tree over 1024-byte chunks. Bao is an encoding of that tree that lets a reader verify any byte range of a file against the root hash while streaming.

**Take:**
- **Combined encoding:** an 8-byte little-endian length, then tree nodes and chunks "concatenated together in pre-order", so decoding is a single forward pass. **Outboard encoding** stores only the tree, and the data stays in the original file. "The decoder verifies the chaining value (CV) of each node as it's read", and "Any output byte returned by the decoder matches the corresponding input byte". The length is not exposed until the final chunk is validated.
- **Slices:** extract a byte range plus only the nodes needed to verify it.
- **Use for us:** keep an outboard tree (about 1/16 of the size at full depth, less if grouped *(ratio from knowledge)*) per large object. Then (a) a partial scrub can verify random ranges of a 50 GB file on an S3 store with range GETs and no full download, (b) a resumed copy can verify what is already there, and (c) a damaged range can be pinpointed and fetched from another place instead of recopying the whole file.
- BLAKE3 is several times faster than SHA-256 on CPUs without SHA extensions *(from knowledge)*. Many ARM boards have SHA-2 extensions (ARMv8 Crypto), which narrows the gap, so measure on the target.
- **Malleability note:** encodings can carry trailing garbage. Verify the encoding's length, not just the decode.

Source: https://github.com/oconnor663/bao/blob/master/docs/spec.md · BLAKE3 spec: https://github.com/BLAKE3-team/BLAKE3-specs/blob/master/blake3.pdf

### PAR2 (Reed-Solomon recovery files)

**What it is.** It adds recovery files to a set of files. Data is split into equal slices, and Reed-Solomon over GF(2^16) makes recovery slices. Any N intact recovery slices repair any N damaged data slices (up to 32768 blocks).

**Take:**
- **Self-checksummed packets.** Each has a 64-byte header with magic, length, an MD5 of the packet, a recovery set ID and a type, so a damaged packet is simply ignored and unknown packet types are skipped. That is good format hygiene for decades: every record carries its own check, and readers skip what they don't understand.
- **Per-slice checksums (MD5 + CRC32) locate damage**, with CRC32 for a fast scan and MD5 to confirm.
- **The PAR 2.0 spec fixed a flaw in the Reed-Solomon construction it was based on** (the matrix could be non-invertible). Do not hand-roll erasure codes; use a reviewed library.
- **Use for us:** optional *within-copy* redundancy for the single-copy-at-a-time case, such as the drawer disk. A few percent of PAR2-style parity per large object lets a latent sector error be repaired locally without bringing the disk to the NAS. It does not replace copies in other domains.

**Misses:** MD5 is weak against deliberate collisions (fine for accidental damage only). Repair needs all slices of a set present for decoding.

Source: https://parchive.github.io/doc/Parity%20Volume%20Set%20Specification%20v2.0.html

### rsync and zsync (delta transfer) *(from knowledge, not re-checked)*

- **rsync:** the receiver sends weak rolling checksums plus strong checksums per block, and the sender finds matching blocks at any offset. Useful for repairing a slightly damaged large file without moving all of it, but Bao ranges plus our own digests do this more simply for immutable objects.
- **zsync:** the rsync algorithm inverted. A precomputed control file published next to the file lets the client compute the delta over plain HTTP range requests, with no server logic. This fits dumb object stores, and the outboard Bao tree plays the same role.
- Sources: https://rsync.samba.org/tech_report/ · http://zsync.moria.org.uk/paper/

---

## 8. Numbers for design

### Disk failure (whole device)

| Source | Figure |
|---|---|
| Large public drive-statistics dataset, 2024 (about 299k HDDs) | **AFR 1.57%** for 2024, lifetime 1.31% (2023: 1.70%) — https://www.backblaze.com/blog/backblaze-drive-stats-for-2024/ |
| "Disk failures in the real world: What does an MTTF of 1,000,000 hours mean to you?", FAST 2007 | Datasheet MTTF 1.0–1.5 M h implies ≤ 0.88% AFR. Field annual replacement rates are **typically 2–4%, up to 13%** on some systems — https://www.usenix.org/conference/fast-07/disk-failures-real-world-what-does-mttf-1000000-hours-mean-you |
| "Failure Trends in a Large Disk Drive Population", FAST 2007 | SMART alone cannot predict individual failures. Temperature was less correlated than believed. *(Age curve from knowledge: roughly 2% AFR in year 1 rising to about 8% by year 3 for that population)* — https://www.usenix.org/conference/fast-07/failure-trends-large-disk-drive-population |
| "Flash Reliability in Production: The Expected and the Unexpected", FAST 2016 | Flash replacement was **4–10% over 4 years** (compared with HDD 2–9% *per year*), but flash has *more* uncorrectable errors (next table) — https://www.usenix.org/conference/fast16/technical-sessions/presentation/schroeder |

**Design reading:** plan for **3–5% per year per device** as a conservative AFR for cheap consumer HDDs, SD cards and NAS disks. Treat **correlated failure** (same box, same power, same batch, same site, same user error) as the main risk. Independent-failure math is optimistic.

### Latent errors and silent corruption

| Source | Figure |
|---|---|
| "An Analysis of Latent Sector Errors in Disk Drives", SIGMETRICS '07 | **3.45% of 1.53 M disks** developed latent sector errors within 32 months. Nearline (consumer-class) disks are much more affected than enterprise disks, and the fraction rises with age and capacity — https://research.cs.wisc.edu/adsl/Publications/latent-sigmetrics07.html |
| "An Analysis of Data Corruption in the Storage Stack", FAST '08 | Over 41 months and 1.53 M disks, checksum mismatches (silent corruption) hit **0.86% of nearline** and **0.065% of enterprise** disks. Damage is clustered: in >50% of cases on nearline disks the neighbouring block was also bad. Scrubbing found about 49% (nearline) and 73% (enterprise) of mismatches. RAID groups were scrubbed about **once every two weeks** — https://www.usenix.org/legacy/event/fast08/tech/full_papers/bairavasundaram/bairavasundaram_html/index.html |
| "Flash Reliability in Production", FAST 2016 | **20–63% of drives** had at least one uncorrectable read error in their first 4 years (2–6 per 1,000 drive days). **30–80%** developed bad blocks. After 2–4 bad blocks, there is a 50% chance that hundreds follow. A month after one uncorrectable error, the chance of another is about 30% (compared with a 2% base rate). |

**Design readings:**
1. Silent damage on a cheap disk is *expected* over decades, not rare. Every object needs end-to-end checksums that we check ourselves; do not rely on the drive's ECC.
2. **Errors cluster in space and time.** After one mismatch on a place, raise that place's verification priority at once and treat its other copies as less trusted (lower the "counts toward copies" weight until a full scrub passes). This mirrors the FAST '16 finding that a recent error multiplies the chance of the next.
3. Unread data can rot unseen. Only reading finds latent errors, so **scrub everything on a fixed maximum interval**, including the drawer disk.

### How often to scrub

- Ceph defaults: light scrub daily to weekly, **deep scrub weekly** (max interval enforced).
- Enterprise arrays in FAST '08: deep scrub about **every 2 weeks**.
- OpenZFS ships weekly and monthly timers. Monthly is common for large home pools.
- Cassandra: full repair every 1–3 weeks, and always shorter than the tombstone window.
- Academic model: "Disk Scrubbing in Large Archival Storage Systems", MASCOTS 2004, shows that mean time to data loss improves sharply with scrubbing, with diminishing returns as frequency rises *(from knowledge, not re-checked)*.

**Suggested Smriti defaults** (to be tuned with the simulator):
- Online places (server folder, NAS): full deep verify every **30 days**, spread evenly (about 1/30 of the bytes per day, deterministic rotation like restic `n/t`).
- Object store: verify every **90 days** by full read, or monthly by Bao random-range sampling plus a full read once a year. Egress costs money, so make the budget configurable in bytes per month.
- Drawer disk: full verify **on every attachment**, if time allows; resume across attachments, with a maximum of **6–12 months** between attachments. Overdue means a warning, and then the disk no longer counts toward fresh copies.
- New objects: read back once at acceptance (G2), then verify again in the first scrub cycle (early-life errors cluster).
- After any error on a place: run an error scrub of the same neighbourhood (same directory or pack, nearby objects) at once.

### Cost of fsync

| Device (measured, one benchmark post) | fsync latency |
|---|---|
| 5400 rpm laptop HDD / USB-3 portable HDD | 45 ms / **66 ms** |
| 7200 rpm desktop or enterprise SATA | 17–25 ms |
| Consumer SATA SSD (no power-loss protection) | 0.5–9.3 ms |
| Consumer NVMe | 0.5–9.6 ms |
| Enterprise NVMe with power-loss protection | 0.14 ms |
| RAID controller with battery-backed cache | 0.04 ms |

Source: https://www.percona.com/blog/fsync-performance-storage-devices/ (database-vendor benchmark, Linux, 2018).

**SD and eMMC:** we found no primary measurement with clean millisecond figures. A mobile I/O study (MSST 2016) shows that frequent small fsyncs dominate eMMC write latency and interact badly with ext4 journaling ("journaling of journal"): https://homes.luddy.indiana.edu/fchen25/publications/pdf/msst16-mobile.pdf. A 2020 study of synchronous writes finds SD cards slow because of a basic flash translation layer: https://arxiv.org/abs/2002.07515. **Working assumption:** budget **10–100 ms per fsync on SD/eMMC, with occasional stalls of seconds** during internal garbage collection, and assume some cheap cards or USB bridges *ignore* cache flushes. **Action:** ship a `smriti probe-disk` that measures fsync latency and checks read-back on each place, and feed the measured distribution into the simulator's latency model.

**Design readings:** with about 3 fsyncs per accepted file (file, directory, journal), a USB HDD manages only about 5 files/s if done one by one. **Group commit:** batch many files' data fsyncs, then one directory fsync per directory, then one journal fsync, then issue all their receipts together. Receipts are delayed but each is still truthful (G2). Do not run the journal on the SD card if a better disk is attached. If the server boots from SD, put the journal on the data disk.

---

## 9. Take / Adapt / Reject

### Take (use as is)

1. **Write-once, content-named object files** (restic, casync, git-annex keys). Never modify a stored file. Derived versions are new objects with a `derived_from` link (G3).
2. **"Publish a reference only after its target is durable"**, with readers reading in reverse order (restic). This is the one ordering rule for every place, including object stores with no rename.
3. **The safe-write recipe:** temp file → fsync → no-replace rename or link → fsync dir → read-back verify → journal append and fsync → receipt (ALICE, fsync(2)). Use `RENAME_NOREPLACE` or `link()`, and `If-None-Match: *` on object stores (G2, G3).
4. **fsync error = content unknown.** Never retry and trust. Rewrite from the source and mark the place suspect (ATC 2020 fsync-failure study).
5. **A journal with per-record length + checksum + COMMIT**, where recovery stops at the first bad record (borg, ALICE append finding). Add hash chaining (each record includes the previous record's hash), as TigerBeetle does (G7, G9).
6. **Index = cache.** It is rebuildable from object files + manifests + journal, with a canonical, deterministic encoding so the rebuild is byte-identical (borg, restic, casync) (G6). Test it in the simulator: after every run, rebuild and compare bytes.
7. **Per-place UUID written on the medium** (git-annex). Recognize the drawer disk by its identity file, not its mount path. A different disk on the same path is a different place (G9).
8. **Drop-with-held-proof** (git-annex LOCKCONTENT / REMOVE-BEFORE). Before removing a copy, obtain time-bounded holds from the other copies' places, verify them, and make the removal fail if it executes after the deadline (G5).
9. **Two-level check, then repair** (BagIt complete/valid, Ceph scrub/deep scrub, Tahoe checker/verifier/repairer). Name the states explicitly: `listed`, `verified@time`, `damaged`, `missing`.
10. **Deterministic rotating scrub with a hard maximum interval** (restic `n/t`, Ceph `osd_scrub_max_interval`, git-annex incremental fsck). It is resumable from a checkpoint (ZFS), with repair ahead of routine verification (ZFS resilver rule) (G8).
11. **Simulator built like the TigerBeetle VOPR:** seeded, sticky faults, misdirected writes, torn pending writes on crash, a latency model of min + exponential, and a **fault atlas** that guarantees at least the policy's survivable set stays intact, so every invariant break is a real bug.
12. **Self-describing declaration files and a human-readable spec in every store** (OCFL NAMASTE, BagIt `bagit.txt`). Use the hashed n-tuple directory layout (OCFL ext 0004: sha256, 3×3) for objects.
13. **Permanent removal records.** Tombstones are never garbage collected, because a drawer disk can come back after a year (Cassandra resurrection lesson).
14. **Static memory budgets.** Fixed-size queues set at startup, and backpressure instead of growth (TigerBeetle) (G10).

### Adapt (take the idea, change the details)

1. **Failure domains as a typed tree** (CRUSH), but declared by a human, not computed: `site / device / volume`. Copy count = distinct nodes at the policy's level among *fresh-verified* copies. Striped volumes, reflinks and ZFS `copies=2` all collapse to one node (G4).
2. **Trust as verification freshness** (git-annex trust levels). A copy counts toward the removal rule only if verified within `max_age` (per place type). A place with recent errors is temporarily untrusted until a clean full scrub (FAST '08/'16 clustering).
3. **The location log** (git-annex) becomes **a hash-chained journal with logical clocks**, not wall-clock last-writer-wins. Places merge journals deterministically (union of records, ordering by (lamport, place-uuid)), and conflicting facts are kept as conflicts for a decision, never silently resolved.
4. **Merkle anti-entropy** (Dynamo, Cassandra) over sorted `(object_id → state)` per place, stored as small tree-node files. It lets us compare the NAS and the object store without a full bucket listing.
5. **OCFL inventory** becomes small per-object manifests (digest, size, algorithms, origin link, logical names) plus a shared journal, so we avoid rewriting a growing JSON per version. Keep OCFL's "sidecar written last" commit marker. Consider an OCFL or BagIt **export** command so the content outlives Smriti.
6. **Bao outboard trees** for large objects, for range-verify on the object store and pinpoint repair, alongside a whole-file SHA-256 that plain tools can check. Keep two algorithms per object (BagIt's in-place upgrade) for decade-scale algorithm migration.
7. **PAR2-style parity** as an optional per-object addition on single-copy-at-a-time media (the drawer disk), via a reviewed RS library. It does not count as a copy.
8. **Group commit** to make fsync costs tolerable on HDD and SD. Batch receipts, never early receipts.
9. **Object store capability probing.** Detect conditional create, versioning and object lock, record the capabilities per place, and choose the strongest safe protocol available.
10. **LOCKSS-style tie-break.** When a checksum mismatches, compare all available copies *and* the stored digests before declaring which is damaged, with "two of three agree" as the rule. Otherwise mark it unresolved and ask a human.

### Reject

1. **Content-defined chunking and packs as the primary format** (restic, borg, casync). It defeats "open the file from the drawer with no software", spreads one file's fate over shared packs, and makes compaction rewrite stable files. Possibly reconsider later for very large, frequently edited derived files only.
2. **Compaction or repacking that rewrites stored files** (borg compact, restic prune repack). Stored files are immutable, and space comes back only by removing whole objects through the proof process.
3. **Repair that discards records to restore consistency** (`borg check --repair`). Repair can only add facts (damaged, missing, restored); it can never delete accounting.
4. **Mandatory encryption with a single key** (restic, borg). A decades-long horizon makes key loss the biggest risk. If encryption is wanted, make it per place (for example only the object store), with key escrow documented.
5. **Wall-clock last-writer-wins merges** (git-annex logs, Cassandra). Clocks on a NAS and an offline disk are unreliable.
6. **Erasure coding across places** (Tahoe-LAFS k-of-N). With 2–4 heterogeneous places it adds reconstruction complexity, and no single place holds a readable file. Whole copies plus optional local parity are simpler and good enough.
7. **Lease or TTL-based deletion** (Tahoe GC, Cassandra gc_grace). Nothing is removed for lack of renewal. Removal is always an explicit, approved, proven decision.
8. **Trusting read-back from the page cache as proof of durability.** Either bypass the cache (O_DIRECT or fadvise) or state plainly that the read-back checks the write path, not the medium. The first scheduled scrub is the real medium check.
9. **Counting reflinks, snapshots, `copies=2` or RAID mirrors inside one box as extra copies.** They share a failure domain (and, for reflinks, the same sectors).
10. **Random-percentage scrubbing as the only strategy** (restic `x%`). It gives no bounded maximum interval. Use a deterministic rotation, and add random sampling on top only if wanted.

### Open questions for the design

- What exact level of the domain tree must removal proof span (for example "≥ 2 devices and ≥ 1 off-site")? Should it be per collection?
- What is the hold or proof protocol for places that cannot hold a lock (a dumb folder, an object store without conditional writes, an offline drawer disk)? The likely answer: the proof is "verified within max_age, plus a journal record that the place is not scheduled for removal", and removal from an offline-only place is never allowed automatically.
- Do we accept SHA-256 only (universal tools) or SHA-256 + BLAKE3 (speed, Bao)? Measure both on the target ARM board.
- How do journal merges behave when two places were written independently during a partition? The simulator must cover split-brain: the server and the NAS each accept files while disconnected.
