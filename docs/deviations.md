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
| Six queue classes | Four: new work, a person's requests, repair, routine checks | Sync between engines runs outside the scheduler: one comparison at a time, at most `COMPARE_PAGE_MAX` pulls in flight, and each pulled object enters as new work through the usual offer; journal shipping is not object work and has one slot per place |
| Comparison pinned to a snapshot root of signed index files at the places | Pinned to snapshot digests given by each engine's index (`ElementSource::snapshot`); a change restarts the comparison under a new session | Index files at places that run no code are not built yet; the digest is the edge's to keep |
| BLAKE3/Bao verified ranges | BLAKE3 over power-of-two pieces with a binary tree of their digests and a proof per piece, bound to the object id, size and piece size | The same guarantee (no unverified byte, resumable at a piece) with a small tree we own; at most 65,536 pieces keep the sender's tree bounded |
| The engine pulls what it lacks, including objects whose copies it lost | The core pulls only objects it does not know; objects it knows but lacks a verified copy of are counted (`lacking_here`) | A pulled object enters as an offer, and the core writes a known object only by repair from its own places; repair from another engine needs a `Source::Peer` and is not built |
| A transfer resumes after any stop | It resumes after a cut of the line; after a restart of the receiver it starts the object again | Not built: re-checking the partial file against the sender's piece digests (a `Leaves` request) was begun and left out of 1.0 |
| Every sync number a live setting of the engine | The sync limits are named fields with defaults (`CompareConfig`, `TransferConfig`), set when a session starts; the core's page size and deadlines are constants (`COMPARE_PAGE_MAX`, `COMPARE_DEADLINE`, `PULL_DEADLINE`) | Not built: live changes through the engine |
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
| The index lives on disk, with a cache of its pages (16 MB by default) | Built as one sorted run of 64 KiB pages (each with its SHA-256), a table of changed records in memory (8 MiB) merged into a new run when full, a sparse index of each page's first id, and a 16 MiB page cache; an object's labels lie in its entry beside its record, so labels are paged too (`Index::labels` and `Engine::labels` give an owned `Vec<Label>`). 1,000,000 generated objects: 30,264 KiB peak; with 3 labels each, 30,600 KiB. The run lies in the engine's folder (`index-pages/`) and is made again from the journals at every opening, never reopened | One level, not a tree of levels: records are never deleted, and a merge is one sequential pass, which is the simplest sound design. Its cost is write amplification: every 8 MiB of changes rewrites the whole run (about 30 merges to build a million objects, 43 s on the build machine) |
| A person resumes a stopped merge under a new writer (`Decision::Resume`) | The engine does not use `Resume`: it carries out the person's choice in the journal files (`resolve`, see [conflicts.md](conflicts.md)): keep a reading, keep both corrections, resume as a new writer (the held records set aside), defer (left out of the merge), or restore from another place, every byte kept in `journal-aside/`, the decision recorded beside the journal | The core's resume lasts one run: the next opening meets the same stop, and the records written under the new writer come after it and are held. Resolving in the files makes the next opening clean. Decisions are files beside the journal, not facts in its chain: the core has no fact for them |
| Run on the ARM box (aarch64) | Checked only: the workspace type-checks for `aarch64-unknown-linux-gnu`; nothing was linked or run on aarch64 | No aarch64 machine was at hand |
| Damaged copies are moved aside (a rename) | Copied to `aside/<object>/<wish>` by `put_new`, then removed from the object folder | `Place` has no rename; the bytes are kept either way |
| Records merged by (record number, place id) | By (record number, writer), the writer being the engine's id; the number is a logical clock | Several places hold copies of one engine's records; the writer is what orders them |
| One scheduler with classes, sync among them | The core's scheduler keeps its four classes; `smriti-control` adds a second, outer turn order over five (sync last), built the same way, with its own stated bound | The core has no sync queue yet; the controller orders the host's work (wishes) across jobs, which the core does not see |
| The engine carries out wishes as the core gives them | `smriti-control` decides which ticket starts next, but `smriti-engine`'s own loop is not routed through it yet: the host (the daemon) submits wishes as tickets | Kept additive while the engine is changed by other work in parallel; the wiring is one call before and one after each wish |
| A health gate "or a command the host runs" | A trait (`HealthProbe`) only; a host that runs a command wraps it in a probe | The library runs no processes; a trait keeps it deterministic under test |
| Job state in the journal | In the control log beside the journal (`control.log`), from which the controller is rebuilt; progress can be raised from the index (`reconcile`) | Control decisions are not facts about objects; the core's journal format stays as it is |
| Place space read with statvfs (unix) and GetDiskFreeSpaceEx (windows) | Through the `fs4` crate (safe API; rustix on unix, windows-sys on windows), no unsafe code of our own; the windows path is type-checked for `x86_64-pc-windows-gnu` only, not run | Keeps `unsafe_code = "deny"` without a deviation; no windows machine was at hand |
| `Engine::alerts()` and "intake never dies of a full disk" | Alerts live in `smriti-control` (`Control::alerts`, `take_alert_events`); the levels come from the host. The engine does not yet call them, and a nearly full place is not yet skipped by the core's write target choice | Both need changes to `smriti-engine` and the core's write planning, which other work changes in parallel; the alert `IntakeRefused` and the `PlaceFilling`/`PlaceFullSoon` levels are ready for that wiring |
| `smriti-cli`: one static program for Linux x86-64 and aarch64 and for Windows | Built and tested on Linux x86-64; the static `x86_64-unknown-linux-musl` build is checked. The aarch64 and Windows builds are not yet built or run; the daemon's signal test runs on unix only | No aarch64 or Windows build machine in this round |
| The engine answers a scan for the places the core named | It answers for the places attached when it carries the scan out | The core asks its first scan in the step that ends the merge, before any place is attached; answered as asked it found nothing and paused an hour, so `smriti check` checked nothing |
| `smriti check --all` checks every copy | Every copy not checked within the last scan pause (`scan_idle_ms`, an hour by default) | It sets the check lead to the shortest age limit less that pause. A lead equal to the age made a copy just checked due again at once, and an object never left the window |
| A lock against two engines on one home | `smriti` takes a create-new lock file in the home folder for every command that writes; `status`, `show` and `rebuild-index` only read | The lock records host and pid; a lock of a process that is not running on this host is taken over on Linux, where `/proc` shows processes. Elsewhere, or for a lock that names no process, it is removed by hand; the message names the file |
| The control API in the daemon, over HTTP with idempotent commands (docs/control-api.md) | `smriti-api` serves it with a blocking server on the standard library and one worker thread that alone drives the engine | The engine is driven by one thread anyway; connections are few and local, one exchange each. An async runtime would add many dependencies and no throughput. gRPC is left for later |
| Each adopted file a journal record of its own when adopted through the API | An adopt job runs the archive until idle after every file, so each item has its final result | Per-item results need the archive's decision on each file; the engine's batch of 256 offers is kept for `Engine::adopt_tree` |
| A person, a reason and the approvers of a decision in the journal | In 1.0.0 they are in the API's event stream and kept answers; the journal records the decision itself | The core's decisions carry no person yet; feature `decision_audit` moves them into the journal |

## Decisions taken in this code

- **The chain hash is an injected trait (`ChainHash`), not a wish.** The core checks the chain of
  many records in one step while it merges journals, and seals each record it commits. A wish and
  an answer per record would split one merge or commit over many steps and make them non-atomic;
  a pure function passed in keeps every step whole. The core holds no implementation: the host
  passes SHA-256, the tests a stand-in. This is the one trait of the core.
- **The simulator is test support of `smriti-core`, not a crate** (see the first row above).
- **A record is committed when `journal_copies_min` attached places (default 2) hold it**, fewer
  when fewer are attached; places that missed records are shipped them later.
