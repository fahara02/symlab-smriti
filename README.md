# Symlab Smriti

Smriti ("what is remembered") is an archive engine that keeps files safe for decades across places
that each fail: a server folder, a small box, an object store, a disk in a drawer. This repository
holds the first code: `smriti-core`, the engine's decisions as a pure state machine, with its attack
tests and a seeded simulator. The places themselves (`smriti-store`) and how files lie on them
(`smriti-layout`) are in their own crates. The plan is in [DESIGN.md](DESIGN.md), the sources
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

## Building

Rust 1.85 or newer. `cargo xtask check` runs the formatting check, clippy with every warning an
error, all tests, and the code standard's own checks (file size, line width, names, layers,
recursion, deviations, requirement trace). `cargo xtask trace` prints which test covers which
requirement. The simulator runs 100 seeds by default; `SMRITI_SEEDS=10000` runs more,
`SMRITI_SEED=n` one alone, `SMRITI_TRACE=1` prints its steps.

## Licence

MIT, see [LICENSE](LICENSE).
