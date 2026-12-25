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

## Use it

`smriti` is one program (a static binary of about 2.3 MB on Linux x86-64) driven by one TOML
file. The session below ran on the build machine, with an invented tree of 12 files in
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

## Building

Rust 1.85 or newer. `cargo xtask check` runs the formatting check, clippy with every warning an
error, all tests, and the code standard's own checks (file size, line width, names, layers,
recursion, deviations, requirement trace). `cargo xtask trace` prints which test covers which
requirement. The simulator runs 100 seeds by default; `SMRITI_SEEDS=10000` runs more,
`SMRITI_SEED=n` one alone, `SMRITI_TRACE=1` prints its steps.

## Licence

MIT, see [LICENSE](LICENSE).
