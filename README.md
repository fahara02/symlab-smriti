# Symlab Smriti

Smriti ("what is remembered") is an archive engine that keeps files safe for decades across places
that each fail: a server folder, a small box, an object store, a disk in a drawer. This repository
holds the first code: `smriti-core`, the engine's decisions as a pure state machine, with its attack
tests and a seeded simulator. The places themselves (`smriti-store`) and how files lie on them
(`smriti-layout`) are in their own crates, and `smriti-engine` runs the core against real folder
places: it carries out the core's wishes with the store and the layout and feeds the answers back.
The plan is in [DESIGN.md](DESIGN.md), the sources
behind it in [RESEARCH.md](RESEARCH.md).

Not certified; no claim of compliance with any standard.

## What the core does

Commands in (an offered object, answers to wishes, a person's decisions, places coming and going),
a step out: numbered events, wishes for the world (write a temporary file, flush, publish without
replacing, read back and hash, hold, remove, append to the journal, scan the index) and the next
deadline. No clock, thread, input, output or dependency; the journal's chain hash is passed in.

- An object is named by the SHA-256 of its whole file; a sender's own digest is kept by name.
- Copies count once per failure domain a person declared (site, device, volume), and only while
  their last check is fresh.
- A receipt comes only after the whole safe-write recipe and the commit of the journal record.
- Removal needs a person's approval and held, freshly checked copies on two other devices, one
  at another site.
- The index is a cache: it is rebuilt from the journals in the places' files, byte for byte.
- Memory is fixed at start; the archive's size lives in the index on disk.

The sixteen guarantees, how each is kept and where it is attacked, are in
[docs/guarantees.md](docs/guarantees.md); each was broken once on purpose
([docs/deliberate-breaks.md](docs/deliberate-breaks.md)). Requirements and their tests are in
[docs/requirements.md](docs/requirements.md); departures from the plan in
[docs/deviations.md](docs/deviations.md).

## Measured

All numbers from the build machine (2 CPUs, a container), release builds unless noted.

| What | Result |
|---|---|
| Simulator, 10,000 seeds | SIM_LINE |
| Faults applied in those seeds | FAULT_LINE |
| Core heap, 1,000,000 objects through an edge that keeps nothing | 1,317,228 bytes after the first thousand, 1,325,420 after the last; peak 1,325,024 bytes (10 s) |
| Core tables at most, default settings (`size_of` × sizes, heap per entry at its limits) | 15,762,432 bytes: window 12,812,288; queues 1,179,648; offers 712,704; journal batch 1,044,480; places 7,168; domains 6,144 |
| Deliberate breaks | 16 of 16 caught by their attack files |

The design table estimated 2.8 MB for the core's tables. The measured worst case is 15.8 MB,
because a window entry is counted with room for 64 copies and four foreign digests; the heap
actually used in the million-object run was 1.3 MB.

## The engine

`smriti-engine` opens folder places (making a folder a place if needed), merges their journals
into the archive, declares and attaches the places, and then carries out every wish one at a
time in the calling thread: writes by the folder place's create-only recipe with the native
layout's manifest and sidecar after the bytes, checks by hash, damaged copies kept aside, holds
and removals on each place's own clock, the journal as one create-only file per record at every
place. The index is a cache with bounded memory: records wait in a table in memory (8 MiB),
then merge into a sorted run of 64 KiB pages on disk, each page with its SHA-256, read through a
16 MiB page cache; it is written whole to a file on close, and
`rebuild_index` makes it again from the places' journals alone. When two copies of the history
disagree, `Engine::open` returns `EngineError::Stopped`; `conflicts` lists every disagreement in
words with each place's reading side by side, `preview` shows what a choice would do, and
`resolve` carries a named choice out (keep a reading, keep both corrections, resume as a new
writer, defer, restore from another place) and records who decided, why and when. The kinds,
their choices and a worked example are in [docs/conflicts.md](docs/conflicts.md). End-to-end tests on real folders
are in `crates/smriti-engine/tests/end_to_end.rs`.

Places also declare their medium and whether they are kept offline, and several disks can be
declared one device; the engine gives the 3-2-1 picture of each object and of the archive.
Objects carry opaque labels, and queries count by label and protection, list the objects a lost
site or device would take, the objects below target and the oldest check by label, all
streamed. The calls are in [docs/queries.md](docs/queries.md).

## Measured: engine, rebuild, reflink, aarch64

On the build machine (a 2-CPU build container with 3 GB of memory), release builds. Peak
memory is the child process's own (`VmHWM`, and `/usr/bin/time -v` for the rebuild).

| What | Result |
|---|---|
| 10,000 invented files adopted at two places (two copies each) | 339 s; peak 7,376 KiB; 120,416 commands, 110,404 wishes, 200 journal records, no failures |
| Index of those 10,000 objects rebuilt from the places' journals | 82 ms; peak 6,164 KiB (`time -v`); same 1,717,063 bytes as the index before |
| 100,000 invented files (269,704,050 bytes in 4,838 groups) adopted at one place | 992 s; peak 24,176 KiB; 701,184 commands, 601,177 wishes, 1,174 journal records, no failures |
| Index of those 100,000 objects rebuilt from the place's journal, after the index file was deleted | 0.79 s; peak 23,380 KiB (`time -v`; 23,408 KiB by `VmHWM`); the same 14,870,055 bytes as the index before |
| The engine's paged index, 100,000 generated objects (built, scanned, looked up, streamed whole) | 0.50 s; peak 16,968 KiB (`time -v`); canonical bytes 8,154,056 |
| The engine's paged index, 1,000,000 generated objects | 44.3 s; peak 30,264 KiB (`time -v`); canonical bytes 81,954,056; page cache full at its 16 MiB budget |
| The same with 3 labels per object (labels kept in the pages) | 100,000: 0.79 s, peak 21,264 KiB; 1,000,000: 51.6 s, peak 30,600 KiB; canonical bytes 164,398,828 |
| Reflink | On an XFS file system made with `reflink=1` (a loop-mounted image in the container): the probe finds reflink, a clone of 1 MiB succeeds with the same bytes, and changing the clone leaves the original unchanged (`tests/reflink.rs`). Btrfs was not tried for clones |
| aarch64 | `cargo check --workspace --all-targets --target aarch64-unknown-linux-gnu` passes. Not linked and not run on aarch64: no aarch64 machine was at hand |

The 100,000-file run used one place, not two, because the places' file system had to fit in
the container's memory (see below); the 10,000-file run used two. The fill and rebuild rows above
were measured with the paged index (before it, with the whole index in memory, the 100,000-object
rebuild peaked at 27,080 KiB and grew with the archive). The generated index entries are records of about 80 bytes (no
sender's digest); real ones with a sender's digest are about 150 bytes, so they take more pages
on disk, within the same memory budgets. The tree itself lay on the build machine's
disk and was only read.

The places in these runs lie on Btrfs in a loop-mounted image held in memory (tmpfs): every
fsync is a real one for Btrfs, but its medium is memory, so the times are those of the engine
and the file system, not of a disk. On an image on the build machine's disk, the probe's
4 KiB write and fsync took 2.7 to 9.5 ms (median 5.8 ms), which would make a fill many times
slower. The rebuild only reads.

## Places beyond folders

`smriti-store` has, besides the folder place:

- **An S3-compatible place** (`S3Place`): create-only by `If-None-Match: *` (a store that does
  not refuse a second create is refused as a place), read back by a fresh `GET`, listings paged
  one level at a time in the folder's order, holds backed by the store's object lock (a legal
  hold or a retention) where configured, removal of the exact version and refused under a lock,
  and a probe of conditional create, object lock and versioning. Requests are signed with SigV4
  written in the crate, over a small HTTP/1.1 client (`http://` only; see
  [docs/deviations.md](docs/deviations.md)). It passes the whole contract against a local MinIO
  server, plain, with legal holds, and sealed (`scripts/s3-test.sh`).
- **Sealing** (`SealedPlace`): encryption per place, off unless a place is wrapped, by
  XChaCha20-Poly1305 in 64 KiB chunks. The identity stays the SHA-256 of the plain file; the key
  file must not lie inside the place. The sealed folder and the sealed S3 place pass the whole
  contract.
- **A read-only external place** (`ExternalPlace`): a store run by someone else, on its own
  declared domain, read over HTTP by a URL template and checked by a digest header or a full
  `GET` on a schedule. Every write, hold and removal is refused by type and never sent.

The folder place was measured on a **CIFS mount** (SMB 3.0, Samba, kernel client), alone and
with the same folder used through its local path at the same time: create-only, no-replace
rename, fsync and the read-back hold; holds do not cross two instances. Details and workarounds
in [docs/cifs.md](docs/cifs.md).

`smriti-engine` has **the restore drill** (`Engine::drill`): objects drawn by a seed (or
chosen), restored from every place into a scratch folder and verified by SHA-256, with a record
of objects, places, results, times and the journal's head, signed with ed25519 and kept beside
the journal at every place. `verify_drill` checks a record offline and recomputes each place's
"proved restorable" verdict from its results. `Engine::rebuild_drill` makes the whole index
again from the places alone into an empty home, as a new machine would, times each phase and
records, signed, whether it equals the live index byte for byte.

## Building

Rust 1.85 or newer. `cargo xtask check` runs the formatting check, clippy with every warning an
error, all tests, and the code standard's own checks (file size, line width, names, layers,
recursion, deviations, requirement trace). `cargo xtask trace` prints which test covers which
requirement. The simulator runs 100 seeds by default; `SMRITI_SEEDS=10000` runs more,
`SMRITI_SEED=n` one alone, `SMRITI_TRACE=1` prints its steps.

## Licence

MIT, see [LICENSE](LICENSE).
