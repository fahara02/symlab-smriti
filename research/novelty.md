# Six ideas: what exists, what would be new, what to build

Research note for Symlab Smriti. Each idea was checked against primary sources (papers, specs, man pages, source
code, docs). A claim of novelty here means "no source found that does this", never more. A patent search was not
done in depth; where an obvious patent turned up it is listed.

Verdict words:

- **keep (new)**: no prior art found for the part we would add.
- **keep (known)**: the method exists; worth building well; credit the source in code and docs.
- **drop**: not worth building.

---

## 1. Cheap comparison of two places over a bad line

### What exists

| Method | Source | What it does |
|---|---|---|
| Merkle-tree anti-entropy | Dynamo paper, SOSP 2007; Cassandra repair docs <https://cassandra.apache.org/doc/latest/cassandra/managing/operating/repair.html> | Hash tree over key ranges; walk down only where hashes differ. Fixed range buckets, so one changed key forces a whole leaf range to be streamed ("overstreaming"). |
| rsync | <https://rsync.samba.org/tech_report/> | Sends the full file list (names, sizes, times), then rolling + strong block checksums for changed files. Content delta inside a file, not set difference. |
| zsync | <http://zsync.moria.org.uk/paper/> | rsync with the checksum list precomputed on the server side; client pulls only missing blocks of one file over plain HTTP. |
| IBLT | "Invertible Bloom Lookup Tables", arXiv 1101.2245 <https://arxiv.org/abs/1101.2245> | Table of (count, key-xor, hash-xor) cells that can list its contents when lightly loaded. |
| IBLT set reconciliation + strata estimator | "What's the difference? Efficient set reconciliation without prior context", SIGCOMM 2011 <https://dl.acm.org/doi/10.1145/2018436.2018462> | Estimate d with a strata estimator (32 strata x 80 cells in the paper), then send an IBLT of about 1.5-2 x d cells. One extra round trip for the estimate. |
| PinSketch / Minisketch | <https://github.com/sipa/minisketch>; Erlay, CCS 2019, arXiv 1905.10518 <https://arxiv.org/abs/1905.10518> | BCH-based sketch: exactly d x b bits for b-bit elements (b <= 64). Optimal size, but capacity must be fixed in advance and decode cost grows about d^2, so practical up to a few thousand. |
| Rateless IBLT | "Practical Rateless Set Reconciliation", SIGCOMM 2024, arXiv 2402.02668 <https://arxiv.org/abs/2402.02668>; Go code <https://github.com/yangl1996/riblt>; Rust ports `riblt`, `do-riblt` on crates.io (not audited) | An endless stream of coded symbols; any prefix decodes once long enough. No estimate of d needed. Overhead peaks at 1.72 symbols per difference (d = 4), below 1.40 for d > 128, tends to 1.35. One-way stream; 4-byte checksums are enough for tens of thousands of differences. |
| Merkle search tree | "Merkle Search Trees: Efficient State-Based CRDTs in Open Networks", SRDS 2019 <https://dblp.uni-trier.de/rec/conf/srds/AuvolatT19.html>; Rust crate `merkle-search-tree` | Ordered, history-independent search tree with Merkle hashes; diff by walking. |
| Prolly tree | Noms <https://github.com/attic-labs/noms/blob/master/doc/intro.md>; Dolt <https://docs.dolthub.com/architecture/storage-engine/prolly-tree> | B-tree with content-defined node boundaries: same contents give the same tree whatever the insert order; diff in O(d log N) node reads. |
| BLAKE3 + bao verified streaming | BLAKE3 spec <https://github.com/BLAKE3-team/BLAKE3-specs>; bao <https://github.com/oconnor663/bao>; bao-tree <https://github.com/n0-computer/bao-tree> | Verify any byte range of an object against its root hash as it arrives, so a transfer can stop and restart at any 1 KiB chunk with no unverified bytes. Outboard tree costs 64 bytes per 1 KiB chunk (about 6%); bao-tree groups chunks (for example 16 KiB) to cut that to about 0.4%. |

### Bytes needed: N = 1,000,000 objects, d differences

Assumptions: object ids are uniform hashes, so 8-byte short ids suffice for the set step (full 32-byte ids are
fetched only for the d found). Node hashes 16 bytes. Figures are order-of-magnitude, one direction.

| Method | d = 10 | d = 1,000 | d = 100,000 | Round trips |
|---|---|---|---|---|
| Send full id list (8 B ids) | 8 MB | 8 MB | 8 MB | 1 |
| rsync-style file list (~60-100 B per entry with names) | 60-100 MB | 60-100 MB | 60-100 MB | 1 + per-file |
| Merkle radix trie, fan-out 16, depth 5 | ~10 KB | ~0.5 MB | > 8 MB (whole tree differs) | 5 |
| Prolly / Merkle search tree, 4 KB nodes, depth 3 | ~100 KB | ~4 MB | whole tree | 3 |
| IBLT + strata estimator (16 B cells) | ~0.5 KB + tens of KB estimator | ~30 KB + estimator | ~2.5 MB + estimator | 2 |
| Minisketch, 64-bit elements | 80 B | 8 KB | 800 KB, decode too slow | 1 (capacity guess) |
| Rateless IBLT (8 B sum + 4 B check + ~1 B count) | ~0.3 KB | ~18 KB | ~1.8 MB | 1 stream |
| Lower bound (about d x 64 bits) | 80 B | 8 KB | 800 KB | - |

Reading the table: tree walks pay depth x fan-out per difference and many round trips (bad on a high-latency
line); sketch methods pay close to the lower bound in one exchange. For a new, empty place, d is about N and a
plain list (or the place index file itself) is cheapest.

### What would be new in our version

Nothing in the core algorithm. The parts that are ours:

- **Reconcile (id, state-hash) pairs, not ids.** A copy that exists but is stale, quarantined or tombstoned then shows
  up as a difference with no second protocol.
- **Resumable by snapshot pin.** Rateless symbols are a deterministic function of (set, index). Pin the set by its
  snapshot root hash; on reconnect the receiver sends (root, symbols received so far) and the sender continues from
  that index. If the root changed, restart (cheap: the lost part is a few KB). We found no source that describes
  resuming a rateless reconciliation stream; the paper does not discuss it. Small, but plausibly new.
- **Passive places.** An S3 store or a removable disk runs no code. Listing 1M keys over the S3 API takes about 1,000
  LIST requests and tens of MB of XML. Instead keep a signed index file (and optionally a stored sketch) at the place,
  updated on each write; compare against it locally. Sketch-over-the-wire is only for two running engines.
- **"Never send the same bytes twice"** = content addressing (skip any object the receiver has by hash) + bao
  ranges (resume inside an object from the last verified chunk) + a persisted partial-transfer record.

### Best design

1. Set step: rateless IBLT over 8-byte short ids of (object id, state hash), pinned to a snapshot root. Fall back to
   a full list when the estimated d exceeds about N/10 (the stream itself tells you: if symbols sent > list size,
   switch).
2. Keep a hash-prefix Merkle trie (fan-out 256) as the local index of each place anyway: it gives the snapshot root,
   lets a person compare two roots by eye, and supports audit. Because ids are uniform hashes, a fixed radix trie is
   already balanced and history-independent; prolly trees add nothing for this key set (they matter for ordered keys
   such as paths).
3. Byte step: BLAKE3 root per object (keep the existing sender hash too); bao-tree outboard with 16 KiB chunk
   groups, kept at the receiving side during transfer only, or kept for large objects to allow verified partial reads.

### Risks

- Short-id collisions (8 B over 1M items: about 3 x 10^-8 per pair-set; still handle it: fall back to full ids on a
  checksum mismatch after decode).
- Rust rateless IBLT ports are young; the reference is 353 lines of Go. Plan to write and fuzz our own against the Go
  output.
- Bad input from a dishonest peer can make decode loop or allocate; bound symbols and memory (the NAS has 1 GB).

### Verdict: **keep (known)**. Credit rateless IBLT (SIGCOMM 2024), the IBLT papers, BLAKE3/bao. Snapshot-pinned resume is a small new detail.

---

## 2. Loss risk as a number per object, and a repair scheduler

### What exists

| Source | What it does |
|---|---|
| git-annex numcopies / trust <https://sources.debian.org/src/git-annex/10.20250416-2/doc/trust.mdwn>, <https://man.archlinux.org/man/git-annex-numcopies.1.en> | Count copies; untrusted repos do not count; `mincopies` floor. A count, not a probability; no age of last check. |
| HDFS low-redundancy queues (HDFS-13284 <https://issues.apache.org/jira/browse/HDFS-13284>) | Five priority queues; queue 0 for last-replica blocks; work taken from the highest queue first. |
| Ceph recovery priority <https://docs.ceph.com/en/latest/rados/configuration/osd-config-ref/> | Placement groups ordered by degradation; manual `force-recovery`. |
| Storj repair checker <https://pkg.go.dev/storj.io/storj@v1.91.2/satellite/repair> | Per-segment score from a negative-binomial survival model with a node failure rate; lowest score repaired first. Docs note the independence assumption is unrealistic. Closest prior art for a per-object number. |
| Patents US 9,075,773 and US 9,305,666 "Prioritized repair of data storage failures" <https://patents.justia.com/patent/9305666>; US 10,055,317 deferred maintenance by loss-risk assessment <https://patents.justia.com/patent/10055317> | Repair priority from MTTDL / loss probability. Patent space exists; avoid copying claims; legal check before any commercial use. |
| Backblaze durability math <https://www.backblaze.com/blog/cloud-storage-durability/> | Poisson model, 17+3 shards, 11 nines; the same post says the number "doesn't matter" next to human and correlated causes. |
| "Mean Time to Meaningless: MTTDL, Markov Models, and Storage System Reliability", HotStorage 2010 <https://static.usenix.org/event/hotstorage10/tech/full_papers/Greenan.pdf> | MTTDL misleads; propose expected bytes lost per period (NOMDL). |
| "A Fresh Look at the Reliability of Long-term Digital Storage", EuroSys 2006, arXiv cs/0508130 <https://arxiv.org/abs/cs/0508130> | Model with latent faults (present long before detected) and correlated faults; the best levers are fast detection, cheap automatic repair and independent replicas. This is the closest prior art to "age of last verification" in a loss model. |
| LOCKSS: "Preserving Peer Replicas by Rate-Limited Sampled Voting", SOSP 2003 <https://dl.acm.org/doi/10.1145/945445.945451> | Peers compare by sampled polls and repair from agreeing peers. |
| "A Clean-Slate Look at Disk Scrubbing", FAST 2010 <https://usenix.org/conference/fast-10/clean-slate-look-disk-scrubbing>; "Understanding latent sector errors and how to protect against them", FAST 2010 <https://static.usenix.org/events/fast10/tech/full_papers/schroeder.pdf> | Scrub scheduling as optimisation (mean latent error time); staggered scrubbing works well on field data. These are the "risk-based scrubbing" papers. |

### What would be new

The parts are known. What we did not find in any source: **one per-object number that combines (a) place failure
rates, (b) shared failure domains between copies, and (c) time since each copy was last read and verified, with one
scheduler that chooses between "verify an existing copy" and "make a new copy" by the same currency (risk removed
per unit of cost).** Storj does (a); the EuroSys 2006 model does (c) analytically for a whole system; scrub papers
do (c) per disk. Combining them per object at small scale looks new, but this is a weak claim given the patents
above. Treat it as "probably new combination", not as an invention.

### Best design

- Per copy c at place p, over a horizon T (say one year):
  - whole-place loss: `1 - exp(-lambda_p * T)`;
  - hidden damage since last verify, growing with age a_c: `1 - exp(-mu_p * (a_c + T))`. Verification resets a_c to 0.
- Shared domains (same building, same account, same power, same disk model batch) as common shocks
  (Marshall-Olkin style): one event kills every copy in the domain. With at most about 6 copies, compute the exact
  probability that all copies are lost by enumerating domain events (2^k states), no approximation.
- Report risk as "nines" (-log10 p) so tiny numbers stay readable, and report expected bytes lost per year for the
  whole archive (the NOMDL point), not MTTDL.
- Scheduler: for each candidate action (verify copy c; copy object to place q), risk drop / cost (bytes moved,
  requests, minutes of disk time). Greedy by ratio under a budget per run. Per object the gain shrinks with each
  extra copy, so greedy is a sound heuristic.
- Rules that override the number: never drop below a minimum copy count in distinct domains; a copy never counts if
  it shares a disk with another (the originals-keep folder, reflink views).
- Determinism: the pure core must give the same plan on every machine. Avoid platform `exp`/`log`; use fixed-point
  log-probabilities or a lookup table.

### Risks

- The rates are guesses; false precision invites trust. Show inputs next to the number, and default to pessimistic rates.
- The real causes of loss for small archives are human and correlated (wrong disk wiped, account closed, ransomware,
  forgotten key). Model them as domains and rates too, or the number will look far too good.
- Patent risk for a commercial product (see above).

### Verdict: **keep (known)** for the model pieces, credit Storj, the EuroSys 2006 model and the scrubbing papers. The combined verify-or-copy scheduler is a **probably new combination**, not proven.

---

## 3. Self-repairing offline disks (parity beside the files)

### What exists

| Source | What it does | Overhead / protection |
|---|---|---|
| PAR2 spec <https://parchive.github.io/doc/Parity%20Volume%20Set%20Specification%20v2.0.html>; Par3 draft <https://parchive.github.io/> | Reed-Solomon over GF(2^16) recovery blocks for a set of files; MD5/CRC per slice to find bad slices. | Any m bad slices repaired with m recovery slices. |
| dvdisaster <https://manpages.debian.org/trixie/dvdisaster/dvdisaster.1.en.html> | RS02/RS03 "augmented image": parity written onto the same medium as the data. | Exactly the "parity beside the files on one medium" idea, for optical discs. |
| ZFS `copies=2`, Btrfs DUP | Two copies of every block on one device. | 100% overhead; survives bad sectors, not device loss. |
| SnapRAID <https://www.snapraid.it/manual> | Parity on separate disks for a set of disks. | Survives whole-disk loss in an array; does not protect a lone offline disk. |
| Backblaze Vaults <https://www.backblaze.com/blog/vault-cloud-storage-architecture/> | 17+3 (later 16+4) shards across 20 machines. | Cross-device, not within a disk. |
| Intra-disk redundancy: "A new intra-disk redundancy scheme for high-reliability RAID storage systems in the presence of unrecoverable errors", ACM TOS 2008 <https://dblp.uni-trier.de/rec/journals/tos/DholakiaEHIMR08.html>; FAST 2010 field evaluation <https://static.usenix.org/events/fast10/tech/full_papers/schroeder.pdf> | Interleaved parity inside one disk against sector errors; interleaving matters because errors cluster. | Small overhead gives large gains against sector errors. |
| Rust RS crates | `reed-solomon-erasure` (GF(2^8), at most 256 shards); `reed-solomon-simd` <https://github.com/AndersTrier/reed-solomon-simd> (Leopard-RS, GF(2^16), O(n log n), SIMD, tens of thousands of shards). Neither detects corrupt shards: the caller must know which are bad. | - |

Latent sector error data: "An Analysis of Latent Sector Errors in Disk Drives", SIGMETRICS 2007
<https://research.cs.wisc.edu/adsl/Publications/latent-sigmetrics07.html> (1.53M drives, 32 months): 3.45% of drives
developed sector errors; more than 80% of affected drives had fewer than 50; errors are not independent and show
strong spatial and time locality; scrubbing found over 60% of them. Vendor unrecoverable-read specs (1 in 10^14 bits
for consumer drives, about one error per 12.5 TB read) are pessimistic next to field data, but they are the number
people quote.

### Overhead vs protection (worked example)

One 1 GiB pack, 64 KiB blocks = 16,384 blocks, BLAKE3 hash per block (to turn errors into known erasures, which RS
repairs at full strength: m parity blocks fix m erasures, versus m/2 unknown errors).

| Parity | Extra space | Repairs |
|---|---|---|
| 0.3% (50 blocks) | 3.1 MiB | 50 scattered bad sectors (the typical worst case above), or one 3 MiB burst |
| 1% (164 blocks) | 10 MiB | any 10 MiB of damage in the pack |
| 5% (820 blocks) | 51 MiB | a scratched region / bad zone of 51 MiB |
| any | - | nothing if the device dies, the controller fails or the disk is lost |

Interleave parity across packs and place it in a different logical region, because bursts cluster. Note that on SSD
and SMR drives logical position says little about physical position, and unpowered SSDs lose charge over time
(JEDEC JESD218 retention classes), so the dominant offline-SSD risk is whole-device, which parity does not cover.

### What would be new

The idea itself is not new (PAR2, dvdisaster, intra-disk redundancy papers). Ours would add: parity that the engine
writes, checks and uses automatically when a disk is attached; per-block hashes so damage is located exactly;
layout informed by the locality data; and the risk model of idea 2 counting "copy with parity" as lower
hidden-damage rate, never as a second copy.

### Best design

- `reed-solomon-simd` with a per-pack parity file (k data blocks + m parity, 64 KiB blocks, default 1-2%),
  per-block BLAKE3 list in the pack manifest, parity file itself hashed and signed.
- Keep files readable without the engine: parity sits in sidecar files, data files untouched (the adopted tree must
  not be rewritten). Optionally also emit PAR2 files so a standard tool can repair decades from now; PAR2 is the format
  most likely to still be readable.
- Repair writes go to a new file then rename (see idea 6 for durability rules); never write in place over the
  damaged original until the repaired copy is verified.

### Risks

- False comfort: parity is not a copy. The risk model must say so.
- Rewriting the parity on every change of a pack is costly; use immutable packs (append, never edit).
- PAR2 tools vary in speed and correctness for very large sets; test the fallback.

### Verdict: **keep (known)**. Credit PAR2, dvdisaster, the intra-disk redundancy and sector-error papers, Leopard-RS.

---

## 4. Views without double space (reflink)

### What exists

| Source | Facts |
|---|---|
| `ioctl_ficlone(2)` <https://man7.org/linux/man-pages/man2/ioctl_ficlone.2.html> | Shares storage; a later write to shared data is copy-on-write and private to the file written. Same filesystem only (EXDEV); offsets block-aligned (EINVAL). Btrfs, XFS (reflink=1), bcachefs, OpenZFS 2.2+. |
| `copy_file_range(2)` <https://man7.org/linux/man-pages/man2/copy_file_range.2.html> | May use reflink or server-side copy, but may also copy the data. No guarantee of sharing. |
| ReFS block cloning <https://learn.microsoft.com/en-us/windows-server/storage/refs/block-cloning> | `FSCTL_DUPLICATE_EXTENTS_TO_FILE`; reference counts per cluster; writes to shared regions are allocate-on-write, so "isolation between the files is preserved". Cluster-aligned, < 4 GB per call, at most 8,175 references per region, same volume, same integrity-stream setting. |
| macOS `clonefile(2)` (APFS) | Whole-file clone, copy-on-write, same volume. |
| git-annex `annex.thin` <https://man.archlinux.org/man/git-annex-unlock.1.en> | Hard links to save space; the man page warns that modifying the file loses the old (possibly only) copy. A real-world record of why hard links are unsafe. |
| OpenZFS 2.2.0/2.2.1 corruption (issue 15526; fixed in 2.2.2 <https://github.com/openzfs/zfs/releases/tag/zfs-2.2.2>) | Copies made through `copy_file_range` could contain zeroed chunks; block cloning raised the odds; cloning was disabled by default in 2.2.1. |
| Our own measurement (see `adoption.md`) | `FICLONE` works on the NAS's Btrfs locally; refused over SMB, where `copy_file_range` makes a full copy. |

### Verified answers

- **Can writing a view change the original?** No, on every filesystem above: the man page (Linux), the ReFS docs and
  APFS semantics all state copy-on-write isolation for data. Metadata (mode, owner, times, xattrs) belongs to
  separate inodes, so it is separate too.
- **Why reject hard links?** One inode, two names. Any in-place write through the view (an editor that saves in
  place, `>>`, a tool opening read-write, a sync tool updating in place) changes the original bytes; `chmod`/`chown`
  on the view changes the original; there is no copy-on-write. git-annex documents the resulting data loss.
  Symlinks have the same problem plus dangling links. Rejected.

### What would be new

Nothing in the mechanism (`cp --reflink`, git-annex, many backup tools already use it). Ours: views are derived data,
rebuilt from the index at any time, and a view never counts as a copy in the risk model.

### Best design

- Use `FICLONE` (Linux), `FSCTL_DUPLICATE_EXTENTS_TO_FILE` (ReFS), `clonefile` (APFS) directly; never
  `copy_file_range` for views. If the clone call fails, the default is to refuse and report "no reflink here", not
  to copy silently. A full copy only by explicit choice.
- After creating a view, check sharing once per filesystem (Btrfs/XFS: `FIEMAP` shared flag) at setup time.
- Views are disposable: a manifest records (view path -> object id); rebuild = delete and re-clone; a check compares
  hashes of view files to object ids and recreates mismatches (someone edited a view: allowed, the original is safe).
- On OpenZFS, require 2.2.2 or later before enabling views.

### Risks

- Shared extents are one physical copy: one bad sector damages original and view together. Views must never count as
  copies.
- Not available on ext4, NTFS, exFAT/FAT, or over SMB/NFS without server-side clone support.
- ReFS limit of 8,175 references per region: many views of one object could hit it.
- Filesystem bugs in young clone code (the OpenZFS case).

### Verdict: **keep (known)**. Credit the filesystem docs; reject hard links and symlinks.

---

## 5. Restore drill as a function, with a signed result

### What exists

| Source | What it does |
|---|---|
| "PORs: Proofs of Retrievability for Large Files", CCS 2007, ePrint 2007/243 <https://eprint.iacr.org/2007/243> | Cryptographic proof that a server can return the whole file, without downloading it. |
| "Provable Data Possession at Untrusted Stores", CCS 2007 <https://web.njit.edu/~crix/publications/acm-tissec11a.pdf> (journal version) | Probabilistic proof by sampling random blocks; weaker than PoR, cheaper. |
| "Compact Proofs of Retrievability", Asiacrypt 2008 <https://iacr.org/archive/asiacrypt2008/53500093/53500093.pdf> | Short PoR proofs. |
| restic `check --read-data-subset` <https://dyn.manpages.debian.org/trixie/restic/restic-check.1.en.html> | Reads a slice (n/t, percent or size) of packs and verifies them; n/t slices are deterministic, so rotating slices covers the repo over time. |
| Tahoe-LAFS `check --verify` <https://tahoe-lafs.readthedocs.io/en/latest/frontends/CLI.html> | Downloads and verifies every share's hashes. |
| Signed statements: in-toto / DSSE <https://github.com/in-toto/attestation>, <https://github.com/secure-systems-lab/dsse> | A standard envelope for "subject + predicate, signed". |

### What would be new

PoR/PDP prove that a store holds bytes; restic and Tahoe-LAFS verify bytes in place. A drill tests more: that the
objects can be rebuilt **at another place using only the archive and the recovery kit** (keys, index, tool version),
which is what fails in practice. As a pure function `drill(seed, snapshot root, place) -> record` it is reproducible:
same seed, same sample, same record bytes. We found no tool that emits a signed, reproducible restore-drill record;
the pieces are all known. Small novelty at most.

### Best design

- Sample size: to see damage affecting a fraction f of objects with confidence c, sample n = ln(1 - c) / ln(1 - f).
  For f = 1%, c = 95%: n = 299. For f = 0.1%: n = 2,995. Sample weighted toward objects with high risk (idea 2) plus a
  uniform part so nothing is never drawn.
- Rebuild each sampled object at the target place from a different source place, verify its BLAKE3 and the
  sender's original hash, then delete (or keep as a fresh copy if the scheduler wants one).
- Record: seed, snapshot root, places, tool version, list of (object id, result), counts, time. Sign it.
- Signing: Ed25519 (RFC 8032) via `ed25519-dalek` 2.x, using `verify_strict`. Ed25519 signatures are deterministic,
  which suits the simulator (same seed, same bytes). Write the signature in the **minisign** format
  <https://jedisct1.github.io/minisign/> (Ed25519 over a BLAKE2b-512 prehash, with a signed "trusted comment") so a
  person can check a record decades later with the standalone `minisign` tool and no Smriti; the `minisign-verify`
  crate (verify only, no dependencies) can do the checking side. Choose dalek for the signing code (widely reviewed
  curve code) and minisign for the file format (independent verifier, simple text files).

### Risks

- The key: a decades-long key will be lost or leaked. Keep the public key in the recovery kit and in the archive;
  plan rotation (new key signs a statement naming the old one).
- A self-signed record convinces only someone who trusts the key; it is a log, not a third-party proof.
- A drill restoring from the same place it checks proves less; always cross places.

### Verdict: **keep (known)**. Credit restic, Tahoe-LAFS, PoR/PDP for the sampling idea, minisign.

---

## 6. Simulated decades

### What exists

| Source | What it does |
|---|---|
| FoundationDB simulation <https://apple.github.io/foundationdb/testing.html>; paper "FoundationDB: A Distributed Unbundled Transactional Key Value Store", SIGMOD 2021 | Whole cluster in one deterministic single-threaded process; fault injection points compiled in only for simulation. |
| TigerBeetle VOPR <https://docs.tigerbeetle.com/about/vopr>; storage fault model <https://github.com/tigerbeetle/viewstamped-replication-made-famous> | Seeded; clock, network, disk stubbed; faults include misdirected reads/writes, latent sector errors, corruption before/during/after write and on read; a fault atlas keeps at least one recoverable copy so failures are real bugs. |
| Jepsen <https://jepsen.io/> | Real systems, real faults, history checking. Not deterministic, not replayable by seed. |
| Antithesis <https://antithesis.com/docs/> | Deterministic hypervisor that runs unmodified software; commercial service. |
| madsim <https://github.com/madsim-rs/madsim>, turmoil <https://github.com/tokio-rs/turmoil> | Rust deterministic simulation, mostly network and time; little or no disk fault modelling. |
| moonpool-sim <https://docs.rs/crate/moonpool-sim/latest> | Rust simulation with storage faults (misdirected reads/writes) modelled on the VOPR. |
| ALICE, "All File Systems Are Not Created Equal", OSDI 2014 <https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai> | Persistence properties differ between filesystems; 60 crash bugs in 11 applications. |
| CrashMonkey + ACE (B3), OSDI 2018 <https://usenix.org/conference/osdi18/presentation/mohan> | Bounded exhaustive crash testing; most crash bugs need 3 or fewer operations and follow fsync-family calls. |
| "Can Applications Recover from fsync Failures?", ATC 2020 <https://www.usenix.org/conference/atc20/presentation/rebello> | After a failed fsync, dirty pages may be dropped and a retry may report success; no tested application handled it fully. |
| "Redundancy Does Not Imply Fault Tolerance", FAST 2017 <https://www.usenix.org/conference/fast17/technical-sessions/presentation/ganesan> | One local fault often spreads to data loss in replicated systems that should have repaired it. |
| Swarm testing, ISSTA 2012 <https://dl.acm.org/doi/10.1145/2338965.2336763> | Vary which faults are enabled per run; finds more bugs than all-faults-always. |

### What would be new

Deterministic simulation is well known. What we did not find: a simulator aimed at **multi-decade archive custody**
where the fault mix is dominated by slow and human causes: places that vanish for years, disks returned from a
drawer holding an old state, clocks reset to a past year, a person wiping the wrong disk, a lost recovery key, a
storage account that stops paying. The technique is borrowed; the fault catalogue and the decade time scale are ours.

### Fault model for files (the simulated filesystem must offer all of these)

Durability and ordering:

- Writes not fsynced may be lost or reordered at a crash.
- Torn writes: only a prefix of sectors (512 B or 4 KiB granularity) of a multi-sector write lands.
- Short writes (write returns fewer bytes); ENOSPC midway.
- Lost fsync: fsync returns an error, the dirty data is dropped, and a later fsync returns success.
- New file, rename or unlink not durable until the parent directory is fsynced; rename can be lost entirely.
- After a crash, files may have the new size with zero-filled content (delayed allocation).
- Removable disk pulled without unmount (exFAT/FAT have no journal); USB bridges that ignore flush.

Media and data:

- Latent sector errors: reads return EIO; clustered in space and time (per the SIGMETRICS 2007 data).
- Silent corruption: read returns wrong bytes with no error (bit flips, byte-level).
- Misdirected writes and reads: right data, wrong place.
- Whole device loss; whole place loss (NAS dead, account closed).
- Rollback: a place reappears with an older state (disk restored from an old image, NAS reverted).

Remote stores:

- S3-compatible stores that list stale results, leave incomplete multipart uploads, give ETags that are not content
  hashes, or throttle; SMB/NFS where fsync may not reach the disk and close-to-open is the only guarantee.

Time and people:

- Clock jumps backward and forward, clock reset to a fixed past date, wrong time zone, FAT 2-second timestamps.
- Human actions: delete a place's folder, plug in the wrong disk under the right label, run two engines on one place,
  edit a file inside a view or inside the archive, lose or replace the signing key.

### Best design

- Pure core: `step(state, event) -> (state, actions)`. All I/O, time and randomness come in as events from the
  simulator or the real driver. No `HashMap` with random seed in the core (use `BTreeMap` or a fixed hasher), no
  platform float functions in decisions, no threads in the core.
- Event-driven time: a priority queue of events; days with nothing happening cost nothing, so 30 simulated years run
  in seconds to minutes.
- Seeded PRNG (for example ChaCha8 from `rand_chacha`) for all choices; swarm testing chooses fault probabilities per
  seed.
- A fault atlas as in the VOPR: by default never destroy every copy at once, so a loss is a bug, not bad luck. A
  separate mode allows it and checks that the engine reports the loss honestly.
- Checks after every step: no object ever lost while a valid copy existed; every reported state is true in the
  simulated world; risk numbers never claim a copy that is gone.
- On failure print: seed, simulated date, event number, and a replay command. Then shrink (fewer events, fewer places)
  automatically.
- Run the real filesystem layer under a CrashMonkey-style harness too (record writes, replay crash states on
  Btrfs/ext4/XFS/NTFS), because the simulated filesystem only knows the faults we wrote down.

### Risks

- The simulator proves the engine against our model, not against the world; keep the model tied to the cited papers
  and update it when real faults are seen.
- Determinism leaks (iteration order, time, float) make seeds stop reproducing; test that two runs of one seed give
  byte-identical traces.
- Rust async runtimes are hard to make deterministic; keeping the core synchronous and pure avoids madsim/turmoil
  for the core; they may still help for the network driver.

### Verdict: **keep (known)**. Credit FoundationDB, TigerBeetle VOPR, ALICE, CrashMonkey, the fsync-failure study. The decade-scale, human-and-clock fault catalogue is our addition.

---

## Verdict table

| # | Idea | Closest prior art | New in our version | Best method | Verdict |
|---|---|---|---|---|---|
| 1 | Cheap comparison over a bad line | Rateless IBLT (SIGCOMM 2024), IBLT/strata (SIGCOMM 2011), Minisketch, Merkle repair, bao | Snapshot-pinned resume of a rateless stream; reconcile (id, state) pairs; signed index files for passive places | Rateless IBLT on 8 B short ids + hash-prefix Merkle trie as index + BLAKE3/bao-tree for bytes; full list when d is near N | keep (known) |
| 2 | Loss risk per object + scheduler | Storj survival score, EuroSys 2006 latent-fault model, scrub papers, HDFS/Ceph queues, MTTDL patents | One number from place rates + shared domains + verify age; verify-or-copy chosen by risk drop per cost (probably new combination, not proven) | Common-shock model, exact enumeration over copies, nines + expected bytes lost, greedy by ratio, fixed-point math | keep (known; combination probably new) |
| 3 | Parity beside files on offline disks | PAR2, dvdisaster RS02/RS03, intra-disk redundancy (TOS 2008), ZFS copies=2 | Automatic use on attach; per-block hashes; layout from sector-error locality; counted as lower damage rate, never as a copy | `reed-solomon-simd`, 64 KiB blocks, 1-2% parity per immutable pack, sidecar files, optional PAR2 output | keep (known) |
| 4 | Reflink views | FICLONE, ReFS block cloning, clonefile, cp --reflink, git-annex | Views as rebuildable derived data, never counted as copies | Direct clone calls only, refuse instead of silent copy, check sharing at setup; reject hard links and symlinks | keep (known) |
| 5 | Signed restore drill | PoR/PDP, restic --read-data-subset, Tahoe-LAFS verify, in-toto | Reproducible drill record from a seed, rebuilt at another place with only the recovery kit, signed | n = ln(1-c)/ln(1-f) sample, risk-weighted + uniform; `ed25519-dalek` signing in minisign format | keep (known) |
| 6 | Simulated decades | FoundationDB, TigerBeetle VOPR, ALICE, CrashMonkey, Jepsen, Antithesis, madsim/turmoil | Decade time scale; fault catalogue with human, clock, rollback and account-loss events | Pure step function, event-driven time, seeded PRNG, swarm testing, fault atlas, shrinking; plus crash-replay on real filesystems | keep (known) |

No idea is dropped. None is new as a method; the new parts are small, specific and listed in the "What would be new"
sections above.
