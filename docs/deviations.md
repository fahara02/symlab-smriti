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
| Copy state `listed` | Not built | Listing a place is not built yet; a copy is known by its receipt and its checks |
| Wishes "list a place", "clone into a view", "compare with another engine" | Not built | They belong to the store, views and sync, later in the order of work |
| A collection may set a stricter removal rule | One rule per archive, held to at least the default by the settings check | Collections are not modelled yet |
| A place with a fresh error is untrusted until a clean full check | Not built | The error history is not kept yet |
| Core tables about 2.8 MB | 15.8 MB at most with default settings, by `size_of`; 1.3 MB of heap used in a run of a million objects | A window entry is counted with room for every place (64) and four foreign digests, not eight places; still within the edges' 32 MB share of the 64 MB aim |
| A failing simulator run shrinks to the shortest run | Not built: a failure prints its seed and `SMRITI_TRACE=1` prints the run | Shrinking needs a recorded run that can be cut; left for later |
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
