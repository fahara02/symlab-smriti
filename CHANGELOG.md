# Changelog

All notable changes are listed here. Versions follow [Semantic Versioning](https://semver.org/).

## [1.0.1] - 2026-12-27

The first release on crates.io. The code is 1.0.0's. The 1.0.0 tag was never published: its
release run stopped because GitHub's runners give /dev/shm several gigabytes, so the acceptance
tests' small place (64 MiB) never filled. CI and the release now mount /dev/shm at 64 MiB on
Linux before the tests, so those tests run there as they do in acceptance.

## [1.0.0] - 2026-12-27

The first release. Nine crates, published together:

- **smriti-core:** the archive as a pure state machine, with no clock, thread, input, output
  or dependency. `Archive::step(now, command)` returns numbered events, wishes with deadlines
  and the next deadline.
  - Objects are named by the SHA-256 of the whole file. Places are named by UUID, inside a
    declared tree of sites, devices and volumes.
  - The journal is a chain of batched records per writer. A record commits once enough places
    hold it, and it is merged at opening, where conflicts and gaps stop for a person.
  - Safe write, check, repair and removal. Removal needs approval, held and checked witnesses
    and holder-measured holds. Per-copy checks are bounded requests.
  - Governance: placement policy with a minimum of approvers, removals with reasons, a holding
    area, retention and a due list.
  - A bounded window, queues and journal batch. Refusals are typed, and each conflict comes
    with its path forward.
  - A journal record that every place refuses waits a pause that doubles per failed round, from
    1 s to at most 60 s, and ends early when a place attaches. So an archive whose places are all
    full rests instead of spinning.
  - Attack tests for every guarantee, each broken once on purpose. A seeded simulator lists
    every failing seed.
- **smriti-store:** the create-only `Place` interface, the folder place (temporary file, fsync,
  rename without replacing, read back and compare), the removable-volume place, and a contract
  suite every place must pass.
- **smriti-layout:** the native layout (OCFL storage extension 0004) and the adopted layout,
  which reads an existing tree and its JSON manifests in place, writing nothing. Includes a
  seeded generator of invented trees.
- **smriti-engine:** runs the core against real places, keeps the index, rebuilds it from the
  files alone, and attaches removable volumes.
- **smriti-sync:** compares two engines by rateless IBLT and moves what is missing.
- **smriti-control:** jobs with progress and an ETA, pause, resume, cancel, priority, and place
  telemetry.
- **smriti-api:** the daemon's control API, HTTP/1.1 and JSON on a unix socket or loopback TCP,
  with a bearer token.
  - Commands are idempotent. A read-only mode is available.
  - Verify-only read-back and certificates (issue and verify).
  - Volume custody, governance and conflict preview and resolution.
  - Reserved endpoints answer `not_built`, naming their feature.
- **smriti-views:** people's views of an archive as folder trees of reflink clones.
- **smriti-cli:** the `smriti` program, also installed as `smr`.
  - Commands: `init`, `verify`, `adopt`, `add`, `status`, `check`, `show`, `remove`,
    `rebuild-index`, `conflicts`, `resolve`, `run` (the daemon) and `completions`.
  - Standard `--help`, and exit codes that say whether the run is complete.

See "Not built, not proven in 1.0.0" in the README for what this release does not do.

[1.0.1]: https://github.com/fahara02/symlab-smriti/releases/tag/v1.0.1
[1.0.0]: https://github.com/fahara02/symlab-smriti/releases/tag/v1.0.0
