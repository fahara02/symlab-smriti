# Deviations from the code standard

A deviation is a numbered, reviewed exception to one rule of the code standard. Each one says
which rule it breaks, where, why, and what could go wrong because of it. A deviation is added
only when a review approves it, and removed as soon as the code no longer needs it.

`cargo xtask check` reads this list:

- Every `#[allow(...)]` or `#![allow(...)]` (and `expect`) in library code (`crates/*/src`, before
  `#[cfg(test)]`) must carry its deviation tag, such as `DEV-001`, in a comment on the same line
  or the line before it.
- A function that the recursion check reports may stay only with a tag on its `fn` line or the
  line before it.
- Every tag used in the code must be listed here, and every deviation listed here must still be
  used somewhere in the code; a stale entry fails the check.

Each deviation is one row of the table below, with its id in the first column.

| Id | Rule | Where | Reason | Risk |
|----|------|-------|--------|------|

## Departures from DESIGN.md (not code-standard deviations)

These are differences between the first code and the plan in `DESIGN.md`, listed so that no
reader takes the plan for what is built.

| Plan | Built | Why |
|---|---|---|
| A crate `smriti-sim` | The simulator lives in `crates/smriti-core/tests/support`, as Shruti's does | It is test code: it may index, unwrap and do plain arithmetic, which library code may not. No second user yet (the store and layout crates come later); it moves to a crate when one needs it |
| S3-compatible place over HTTPS | `http://` only is built in (a small HTTP/1.1 client over `std::net`); `https://` is refused with `RemoteFault::SchemeNotSupported`. Run a local TLS terminator in front of a remote store | A TLS stack (rustls with its crypto provider) is several times the size of the rest of the crate; it can be added behind a feature without changing the place |
| S3 capabilities in `Capabilities` | `Capabilities` keeps its folder fields (reported `No` for an object store); the store's own (conditional create, object lock, versioning) are in `S3Place::probe_store() -> StoreCapabilities` | Adding fields to `Capabilities` would break every other place's code that builds one |
| MinIO downloaded from `dl.min.io` | `scripts/s3-test.sh` takes a community build of the MinIO server source from GitHub, pinned by SHA-256 | `dl.min.io` answers 410 Gone for community server binaries |
| An external store counts as a copy on its own domain | `ExternalPlace` is a `Place` with its declared domain (`domain()`); the drill restores from it and its checks are typed, but the engine still runs folder places only, so it is not yet counted by the engine | Counting it needs the engine to take places of any kind, which is other work in progress; the place's interface is ready for it |
| The drill record kept in the journal, in minisign format | The signed record is a create-only file under `drills/` at every place of the engine, beside the journal, and carries the journal's head (number and chain hash) it was taken at; its format is plain lines with a raw ed25519 signature | A record in the journal itself needs a new fact in the core, which other work owns; anchoring by the head gives the same order. Plain lines verify with ed25519 alone and keep the verdicts readable |
| Six queue classes | Four: new work, a person's requests, repair, routine checks | Sync between engines is not built yet; journal shipping is not object work and has one slot per place |
| Copy state `listed` | Not built | Listing a place is not built yet; a copy is known by its receipt and its checks |
| Wishes "list a place", "clone into a view", "compare with another engine" | Not built | They belong to the store, views and sync, later in the order of work |
| A collection may set a stricter removal rule | One rule per archive, held to at least the default by the settings check | Collections are not modelled yet |
| A place with a fresh error is untrusted until a clean full check | Not built | The error history is not kept yet |
| Core tables about 2.8 MB | 15.8 MB at most with default settings, by `size_of`; 1.3 MB of heap used in a run of a million objects | A window entry is counted with room for every place (64) and four foreign digests, not eight places; still within the edges' 32 MB share of the 64 MB aim |
| A failing simulator run shrinks to the shortest run | Not built: a failure prints its seed and `SMRITI_TRACE=1` prints the run | Shrinking needs a recorded run that can be cut; left for later |
| The edge carries out each step of the write recipe as the core asks it (temporary file, flush, publish, folder flush) | `smriti-engine` notes the source at `WriteTemp`, answers `SyncFile` once the write is staged, and runs the folder place's whole `put_new` recipe (temporary file, fsync, no-replace rename, folder fsync, read back) when the core asks to `Publish`; `SyncFolder` then checks the name exists. No answer the core counts (publish, read back, receipt) comes before the bytes are durable | `Place` has one create-only call, not separate steps; splitting it would put a temporary-file API into every place. A failed fsync is answered at `Publish` as `FlushFailed` |
| The host gives the archive its monotonic moments | The engine's moment is the wall clock at start moved on by the monotonic clock, and at least one millisecond after the last moment given | Two commands in one millisecond would give a rewrite the same moment as the check that found the copy missing, and the older fact would win (seen as an endless rewrite in the first end-to-end run). The engine may run ahead of the host clock by one millisecond per command; times left before a removal's last moment are measured in the engine's moments, so they are never longer than the real time left |
| The index lives on disk, with a cache of its pages (16 MB by default) | `smriti-engine` keeps every record in memory in its canonical encoding (the 10,000-object index file is 1.7 MB, about 172 bytes per object at two places) and writes the whole index to a file on close; at opening it is folded again from the journals | A paged index file is not built yet; the encoded records keep memory small for now, but it grows with the archive |
| Run on the ARM box (aarch64) | Checked only: the workspace type-checks for `aarch64-unknown-linux-gnu`; nothing was linked or run on aarch64 | No aarch64 machine was at hand |
| Damaged copies are moved aside (a rename) | Copied to `aside/<object>/<wish>` by `put_new`, then removed from the object folder | `Place` has no rename; the bytes are kept either way |
| Records merged by (record number, place id) | By (record number, writer), the writer being the engine's id; the number is a logical clock | Several places hold copies of one engine's records; the writer is what orders them |

## Decisions taken in this code

- **The chain hash is an injected trait (`ChainHash`), not a wish.** The core checks the chain of
  many records in one step while it merges journals, and seals each record it commits. A wish and
  an answer per record would split one merge or commit over many steps and make them non-atomic;
  a pure function passed in keeps every step whole. The core holds no implementation: the host
  passes SHA-256, the tests a stand-in. This is the one trait of the core.
- **The simulator is test support of `smriti-core`, not a crate** (see the first row above).
- **A record is committed when `journal_copies_min` attached places (default 2) hold it**, fewer
  when fewer are attached; places that missed records are shipped them later.
