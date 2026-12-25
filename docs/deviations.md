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
