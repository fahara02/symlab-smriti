# Changelog

All notable changes are listed here. Versions follow [Semantic Versioning](https://semver.org/).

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
