# Changelog

All notable changes are listed here. Versions follow [Semantic Versioning](https://semver.org/).

### Removable volumes (smriti-store, smriti-engine)

- `RemovablePlace`: a removable volume as a place, with the folder place's create-only recipe,
  a label (volume id, archive, first-written time, declared media life) and a manifest of every
  file (size, SHA-256), both versioned with one byte form; it passes the contract suite.
- `recognise`: a mounted volume read without writing, as `Ours`, `Unknown`, `OtherArchive` or
  `OursWithDifferences { missing, extra, changed }`.
- Engine: `PlaceSpec::removable` and `VolumeSpec`; `attach_volume` (recognise, check the copies
  read-only, then attach and run what waits), `detach_volume` (away, never missing),
  `label_volume` (a person's decision for a blank volume), `check_renewals`, `volume_age`,
  `volume_check`, `copy_doubted` and `take_volume_events`.
- smriti-core: `Command::CheckPlace(place)`, a person's request to check every copy at a place
  now. Each copy read before the request falls due; a scan in the new `ScanOrder::Place` order
  brings the objects in as a person's requests, under the scheduler's bound, and the ordinary
  check path records what is damaged or missing. `place_check_due` gives the index the rule.
  `attach_volume` sends it after recognition.

### Corrections, the anchored head, views and the share lock

- smriti-core: `Command::Correct(Correction)` records that one object supersedes another, with
  who and why, as `Fact::Corrected` (tag 30). The link is kept both ways (`superseded_by`,
  `supersedes`); the retired object is only hidden (`ObjectRecord::is_current`), never removed by
  it. Corrections are in the simulator's mix.
- smriti-engine: `Engine::correct` with typed `CorrectionRefusal`s from the index;
  `Engine::open_anchored` with a head file outside the places, written after every commit, and
  `check_head` / `resolve_head` with a closed set of `HeadSituation`s and their `HeadChoice`s.
- smriti-views (new): `rebuild_view` builds a people's tree of reflink clones of current objects,
  named by a rule, switched in atomically; `ShareLock` guards a shared folder, judged by the
  share's own clock. See [docs/corrections-and-views.md](docs/corrections-and-views.md).
### smriti-sync 0.1.0 (first code, not released)

- Comparison of two engines' (object id, state) pairs by rateless IBLT (integer-only walk), sans
  IO: the asker wants coded cells until the difference decodes, about 1.35 to 1.7 cells per
  difference; both sets are read in passes; a difference past the budget splits the id space;
  pinned to both snapshots.
- Transfer of missing objects in BLAKE3-verified pieces with a proof per piece, written in order,
  each object accepted only when its whole SHA-256 is its id; resumable after a cut; a request is
  served once.
- Frames with a BLAKE3 tag and a strict decoder.
- smriti-core: `Command::Compare`, the `Compare` and `Pull` wishes, the `Compared` answer and
  event, and `compare_entry` (additive).
### smriti-control 0.1.0 (new crate)

- Process control: jobs (adopt, fetch-back, repair sweep, sync, check sweep) with ids, progress
  in items and bytes, and an ETA from the rate measured while they ran.
- Pause, resume and cancel per job, per class and for everything; cancel hands back queued
  tickets, lets running ones finish and keeps what finished.
- Five priority classes mapped onto the core's scheduler classes (sync last), one cycle of
  shares with a stated wait bound per class, shown with the worst wait seen.
- A bandwidth cap (token bucket on the engine's clock, global and per place), time windows per
  class or per place in local time, and a health gate (a host-supplied probe with typed
  reasons) that holds only its classes.
- A control log of checksummed lines, flushed before each command is answered, from which the
  controller is rebuilt after a power cut.
- Place telemetry: used, free and total bytes per place (statvfs or GetDiskFreeSpaceExW
  through `fs4`, or the place's own probe), growth per day from a bounded ring of samples, the
  last error per place, and a linear "full in N days" forecast with its window.
### Governance: placement policy, holds, retention, removal flows

- Placement policy as journaled facts: ordered rules of a label selector and a target (copies per
  domain level and medium, offline and off-site minimums, retention, a place to leave from a
  moment on); protective rules win; guarantee 5's floor is never lowered.
- Dry runs of any command set: counts, bytes, the objects left out with closed reasons and the
  3-2-1 picture before and after, with no effect.
- Named holds on objects or selectors, set and released by a person with a reason; retention ends
  per object; the due list.
- Removal at the end of retention (everywhere) and leaving a place, with distinct approvers,
  refused while a copy is unreachable unless a person decides; ed25519 removal certificates,
  journaled forever and verified offline (`smriti-engine` now depends on `ed25519-dalek`).

### smriti-core 0.1.0 (first code, not released)
## [1.0.0] - 2026-12-25

The first release: `smriti-core`, `smriti-store` and `smriti-layout`.

### Not built, not proven

- No real installation yet: tested only on invented data and in the simulator.
- The S3-compatible place and the removable-volume place are not built; the folder place is the
  only place.
- Reflink clone success is not proven: every file system on the build machine refused it. The
  refusal path is tested.
- Not built: `smriti-sync`, `smriti-cli` and the daemon, `smriti-ffi`, encryption per place,
  Reed-Solomon parity on removable disks, views built by reflink, the restore drill.
- The tests have not yet run on Windows.

### smriti-core

- The archive as a pure state machine: `Archive::open(settings, chain_hash, now, epoch)` and
  `Archive::step(now, command) -> Step` with numbered events, wishes with deadlines and the next
  deadline. No clock, thread, input, output or dependency.
- Objects named by the SHA-256 of the whole file (given by the edge), foreign digests kept by name;
  places by UUID; a declared domain tree of sites, devices and volumes.
- The journal: batched records numbered by a logical clock, chained per writer by an injected hash,
  committed when enough places hold them; shipped to places that missed records; merged at opening
  by (number, writer), with conflicts and gaps stopping for a person.
- The safe-write recipe as a run of wishes ending in a receipt at commit; checks; damaged copies
  moved aside; repair by the plain rule; removal with approval, held and checked witnesses and
  holder-measured holds.
- A bounded window, bounded queues of four classes and an interleaved scheduler with a stated
  bound; scans and fetches of the index instead of holding the archive.
- The loss-risk number as a display only, in parts per billion.
- A canonical encoding with a strict decoder.
- Attack tests for sixteen guarantees, each broken once on purpose; a seeded simulator with a
  fault atlas that runs every seed and lists all failing seeds.

### smriti-store

- The `Place` interface: `put_new`, `get`, `head`, `list`, `hold`, `hold_status`, `remove`,
  `clone_to`, `probe`. Create-only: nothing replaces an existing file.
- The folder place: temporary file, fsync, no-replace rename, folder fsync, read back and compare
  SHA-256; holds on the place's own monotonic clock, unknown after a restart; reflink or a typed
  refusal, never a copy; bounded listing without recursion; a probe of capabilities and fsync cost.
- `smriti_store::contract`: one check per promise, which every place must pass.

### smriti-layout

- The native layout: OCFL storage extension 0004 (sha256, 3×3), NAMASTE declarations, a canonical
  manifest committed by its `.sha256` sidecar, and a listing rebuilt from the files alone.
- The adopted layout: reads an existing `<root>/<source>/<group>/<file>` tree and its JSON
  manifests in place, moving, renaming and writing nothing; bounded memory per folder; a listing
  that is the same bytes on every run.
- A seeded generator of invented trees, with anomalies on request.

[1.0.0]: https://github.com/fahara02/symlab-smriti/releases/tag/v1.0.0
