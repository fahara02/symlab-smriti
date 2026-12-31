# Symlab Smriti

[![crates.io](https://img.shields.io/crates/v/smriti-core.svg)](https://crates.io/crates/smriti-core)
[![docs.rs](https://img.shields.io/docsrs/smriti-core)](https://docs.rs/smriti-core)
[![CI](https://github.com/fahara02/symlab-smriti/actions/workflows/ci.yml/badge.svg)](https://github.com/fahara02/symlab-smriti/actions/workflows/ci.yml)
[![MIT licence](https://img.shields.io/badge/license-MIT-16100f)](LICENSE)

Smriti (স্মৃতি, "what is remembered") is an archive engine that keeps files safe for decades across
places that each fail: a server folder, a small box, an object store, a disk in a drawer. Disks
die, flushes lie, people restore old backups and delete by hand; an archive that only copies files
around loses them quietly. Smriti decides every step as a pure state machine that can be attacked
with those faults, seed by seed, and gives a receipt only when a file is really safe.

- `smriti-core`: the engine's decisions as a pure state machine, with its attack tests and a
  seeded simulator.
- `smriti-store`: places where copies live (a folder, a removable volume, an S3-compatible
  store, a read-only place over HTTP), written create-only, and the contract every place must
  pass.
- `smriti-layout`: how files lie on a place, natively or in an existing tree adopted as it is.
- `smriti-engine`: runs the core against real places: conflicts for a person, a paged index,
  labels and queries, policy, holds and removal certificates, corrections, drills.
- `smriti-sync`: compares two engines and moves what one lacks, verified piece by piece.
- `smriti-control`: jobs, priorities, time windows, a bandwidth cap, place telemetry and alerts.
- `smriti-views`: people's views of the archive by reflink, and a lock on a shared folder.
- `smriti-cli`: the program `smriti` (short name `smr`) and the daemon.
- `smriti-api`: the control API for other programs (HTTP and JSON on a local socket).

The plan is in [DESIGN.md](DESIGN.md), the sources behind it in [RESEARCH.md](RESEARCH.md). Play
fate against the real core in your browser in the lab, Fifty Winters:
<https://fahara02.github.io/symlab-smriti/>; the documents as pages are behind it, in
<https://fahara02.github.io/symlab-smriti/docs/>.

Not certified; no claim of compliance with any standard.

## Install

```toml
[dependencies]
smriti-core = "1"
smriti-store = "1"
smriti-layout = "1"
```

Or `cargo add smriti-core smriti-store smriti-layout`. Rust 1.88 or newer.

## Not built, not proven in 1.0.0

Said plainly, so nobody relies on what is not there:

- **No real installation yet.** Everything here was tested on invented data, in the simulator
  and in the acceptance suite against the daemon, never on a real archive.
- **Reflink clone success is proven on XFS only** (a loop-mounted image); Btrfs clones and the
  views built by reflink on a real share have not been tried.
- **Planned for 1.1:** removal of the copy on a removable volume as part of one authorization
  (it waits for the volume to be checked in and attached); in 1.0.0 such a copy is left
  (`offline_only`) for a person to remove.
- **Not built:** intake from a drop folder, take-back and export (planned for 1.1); the C
  interface (`smriti-ffi`); Reed-Solomon parity on removable disks; and the control API's
  reserved endpoints (labels, the at-risk and below-target queries, applying retention, views,
  drill, health, telemetry, the event stream over SSE and others; the policy's placement rules
  over the API), which answer `not_built` naming their feature; `GET /v1/status` lists what is
  built.
- **aarch64** is checked (it compiles) but has not been linked or run on such a machine.
- **Windows:** the tests have not yet run on Windows; CI is the first place they will.
- **One exception to the witness rule, by design:** a removal at the end of an object's
  retention, approved by the people the policy asks for with every copy reachable, takes every
  copy and so has no witnesses; the decision is its proof.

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
| Simulator, 1,000 seeds (release build, 1,198 s) | 1,715 simulated years, 9,660,196 steps, 10,005 objects accepted, 2,015 removals, 22,292 index rebuilds compared with the live index; every guarantee held at every step; 586 governance facts, 85 objects removed at the end of retention |
| Faults applied in those seeds | place away 7,142; engine crash 5,311; holder restart 4,872; power cut at a place 3,351; clock jump 2,142; silent corruption 2,053; remove checked against the durable journal 2,041; remove released by a journal answer 1,908; latent sector error 989; file removed by hand 931; old disk restored 817; one kind silently cut short 692; whole place lost 550 |
| Core heap, 1,000,000 objects through an edge that keeps nothing | counted from the heap before the run: 1,773,672 bytes after the first thousand, 1,781,864 after the last, peak 1,786,448 (8.6 s) |
| Core tables at most, default settings (`size_of` × sizes, heap per entry at its limits) | 16,054,784 bytes: window 13,074,432; queues 1,179,648; offers 712,704; journal batch 1,069,056; places 12,800; domains 6,144 |
| Deliberate breaks | 16 of 16 caught by their attack files; sync: 10 of 10 |

The design table estimated 2.8 MB for the core's tables. The measured worst case is 16.1 MB,
because a window entry is counted with room for 64 copies and four foreign digests; the heap
actually used in the million-object run was 1.8 MB.

### Sync between two engines (`smriti-sync`)

Rateless IBLT over (object id, state) pairs, then the missing objects in BLAKE3-verified pieces,
each object checked whole by SHA-256. Release builds on the build machine.

| What | Result |
|---|---|
| Cells to decode d differences among 200,000 objects (calm line) | 1.70 per difference at d = 10, 1.40 at 100, 1.34 at 1,000 and 5,000 |
| Bytes on the line for the comparison (both ways, calm line) | 116 per difference at d = 10, 78 at d = 1,000; 264 bytes in all when nothing differs |
| 1,000,000 objects, line with drops, repeats and cuts | d = 10: 14 cells, 1,200 bytes, heap peak 1.27 MB; d = 1,000: 1,383 cells (1.38 per difference), 82,917 bytes, heap peak 1.45 MB; d = 5,000: 6,786 cells (1.36), 551,600 bytes, heap peak 2.2 MB |
| Difference past a 256-cell budget (d = 2,500) | decoded in 15 splits, never more than 256 cells held |
| Simulation, 24 seeds, slow line that drops (to 15 %), repeats, damages, forges pieces and cuts | Both ways, 23,554 differences in all: converged every seed, 0 bytes written unverified; comparison 3,329,624 bytes (141 per difference); piece bytes 61,410,295 sent for 51,942,874 needed (1.18, the rest pieces asked again after losses and forged pieces); comparison heap peak 1,306,502 bytes |
## Use it

`smriti` (short name `smr`) is one program driven by one TOML file. Every command has
`--help` (`smr help resolve`, `smr check --help`), `smr completions bash|zsh|fish|powershell`
prints a completion script, and the exit codes are listed in `smr --help`. The session below ran on the build machine, with an invented tree of 12 files in
`tree/<source>/<group>/`, each with a JSON manifest beside it. The output is copied unchanged;
`[exit n]` is the exit code. After `verify`, `SMRITI_CONFIG=smriti.toml` was set, so later
commands name no file. The places, sites and devices are those of the example that
`smriti init` writes: places one and two on two devices at site north, place three at site
south.

```text
$ smriti init smriti.toml
wrote smriti.toml; edit it, then run: smriti --config smriti.toml verify
[exit 0]
$ smriti verify -c smriti.toml
note: place "one": folder ./places/one not there yet (made at first use)
note: place "two": folder ./places/two not there yet (made at first use)
note: place "three": folder ./places/three not there yet (made at first use)
config ok: 3 places, home ./smriti-home
[exit 0]
$ smriti adopt tree
adopted tree: 12 files offered, 0 held back (stated hash differs), 0 not objects
accepted 12, kept before 0, not accepted 0
[exit 0]
$ smriti status
objects   12 (444 B)
copies    verified 36, damaged 0, missing 0, set aside 0, removed 0
target    3 copies; 0 objects below it
places
  one            12 verified  north/disk-a/disk-a-1
  two            12 verified  north/disk-b/disk-b-1
  three          12 verified  south/disk-c/disk-c-1
by site   north 24, south 12
by device disk-a 12, disk-b 12, disk-c 12
oldest check  02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43 at two, read at 1798186727297 ms
loss risk     worst object 4 nines; 0 B expected lost per year
[exit 0]
$ smriti check
checked: 0 copies read whole, 0 written again, 0 failures met
objects   12 (444 B)
copies    verified 36, damaged 0, missing 0, set aside 0, removed 0
target    3 copies; 0 objects below it
places
  one            12 verified  north/disk-a/disk-a-1
  two            12 verified  north/disk-b/disk-b-1
  three          12 verified  south/disk-c/disk-c-1
by site   north 24, south 12
by device disk-a 12, disk-b 12, disk-c 12
oldest check  02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43 at two, read at 1798186727297 ms
loss risk     worst object 4 nines; 0 B expected lost per year
[exit 0]
$ smriti show 02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43
object    02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43
size      37 B (37 bytes)
marks     none
valid     3 copies; loss risk 4 nines
copies
  two        verified at 1798186727297
  one        verified at 1798186727573
  three      verified at 1798186727929
[exit 0]
$ smriti remove 02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43 --place one --approve
removed the copy of 02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43 at one
[exit 0]
$ smriti remove 02810a42a65d438f54b46621ebc9d318e82a369f60f5513d015e678416211b43 --place two --approve
not removed: too few checked copies on other devices. The approval is recorded and is carried out once the proof is at hand.
[exit 3]
$ smriti rebuild-index
rebuilt index: 12 objects, 1538 bytes
live index file: the same, byte for byte
[exit 0]
```

The first removal had its proof (checked copies on two other devices, one at another site);
the second did not, so the copy stays and the approval waits in the journal. `status`, `show`
and `check` take `--json` for scripts. Exit codes, the configuration keys and the commands are
listed in [crates/smriti-cli/README.md](crates/smriti-cli/README.md).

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

## The control API

`smriti-api` is how a host program in another language drives the daemon: HTTP/1.1 and JSON
on a unix socket (loopback TCP where there is none), a bearer token read from a file the
operator made, an idempotency key on every command, jobs with per-file results, and an event
stream a host follows from a stored cursor across restarts of either side. The wire contract,
with what 1.0.0 builds and what is reserved, is [docs/control-api.md](docs/control-api.md); a
small Go client is in [docs/control-api-go-client.md](docs/control-api-go-client.md).

`smriti run` serves it when the configuration file has an `[api]` table:

```toml
[api]
socket = "api.sock"          # or: port = 0, loopback TCP on a port the system chooses
token_file = "api.token"     # made by the operator, mode 0600
offer_roots = ["incoming"]   # folders offered files may be read from
fetch_roots = ["restored"]   # folders fetched files may be written to
```

The acceptance suite (`crates/smriti-cli/tests/acceptance.rs`) runs the program this way and
attacks it as an operator's acceptance asks: hard kills during intake and during jobs, copies
deleted or damaged by hand, the home folder deleted, disks that turn out to be one device, and
removals asked without their proof.

Places also declare their medium and whether they are kept offline, and several disks can be
declared one device; the engine gives the 3-2-1 picture of each object and of the archive.
Objects carry opaque labels, and queries count by label and protection, list the objects a lost
site or device would take, the objects below target and the oldest check by label, all
streamed. The calls are in [docs/queries.md](docs/queries.md).
Removable volumes, disks carried away and brought back, are places too (`RemovablePlace`): a
label says which volume and which archive, a manifest lists every file. When the host says a
volume is mounted, `Engine::attach_volume` recognises it (ours, unknown, another archive's, or
ours with files missing, extra or changed), checks its copies without writing, and only then
attaches it and asks the archive to check every copy there now (`Command::CheckPlace`, served
as a person's requests), beside the writes waiting for it; `detach_volume` makes its copies away, never
missing. An unknown volume is written only after a person labels it (`label_volume`), and a
renewal warning comes when a volume reaches four years or its media's declared life. Tests are
in `crates/smriti-store/tests/removable_volume.rs` and `crates/smriti-engine/tests/removable_volume.rs`.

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
- **Sealing** (`SealedPlace`): encryption at rest, off unless a place is wrapped. Each object
  is sealed with its own data key by AES-256-GCM in 64 KiB chunks; data keys are wrapped
  (AES-KW) by per-tenant key-encryption keys kept in the home and escrowed offline, so a place
  holds ciphertext only and destroying a key reaches copies out of reach. The identity stays
  the SHA-256 of the plain file. Copies sealed per place before (XChaCha20-Poly1305) are still
  read. The sealed folder and the sealed S3 place pass the whole contract. See
  [docs/encryption.md](docs/encryption.md).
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

Rust 1.88 or newer. `cargo xtask check` runs the formatting check, clippy with every warning an
error, all tests, and the code standard's own checks (file size, line width, names, layers,
recursion, deviations, requirement trace). `cargo xtask trace` prints which test covers which
requirement. The simulator runs 100 seeds by default; `SMRITI_SEEDS=10000` runs more,
`SMRITI_SEED=n` one alone, `SMRITI_TRACE=1` prints its steps.

## Licence

MIT, see [LICENSE](LICENSE).
