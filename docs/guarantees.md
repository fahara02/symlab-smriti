# Guarantees of smriti-core

What the core promises, how it keeps each promise, and where each is attacked. A guarantee is
written here only when its attack file exists and passes. Every attack file is in
`crates/smriti-core/tests/guarantees/`; the seeded simulator in `crates/smriti-core/tests/simulation.rs`
checks all of them after every step of every seed. Each guarantee was broken once on purpose: see
[deliberate-breaks.md](deliberate-breaks.md).

The core decides; the edges (store, layout) do. Promises about bytes on a medium hold only as far as
the edge keeps its contract (flush means flushed, no-replace means no-replace, a hold is measured on
the holder's own monotonic clock). The simulator models edges that break that contract (flushes that
lie, torn and misdirected writes) and checks that the core still never claims more than it was told.

| # | Guarantee | How it is kept | Attack file |
|---|---|---|---|
| 1 | No silent loss | An accepted object's entry and its copy records are never dropped by any fact; a copy's state changes only by a fact, and only a newer read replaces an older one; away is never missing; removal is a permanent tombstone | `no_silent_loss.rs` |
| 2 | Accepted means durable | The receipt follows temp, flush, no-replace publish, folder flush, read back, and the commit of the journal record by enough places; a failed flush means writing again from the source | `accepted_means_durable.rs` |
| 3 | The original is never replaced | No wish writes over a file; a name with other bytes is a mismatch, recorded as damage; damaged files are moved aside, kept; derived objects are new objects | `original_never_replaced.rs` |
| 4 | Copies counted by what fails together | One count per distinct node at the counting level, only for copies verified within their place's age; repair writes only where it raises that count | `copies_counted_by_domain.rs` |
| 5 | Removal needs proof | Approval; witnesses on two other devices, one at another site (by default, never weaker); holds measured by the holder, counted conservatively from when they were asked, less a margin; checks after the hold; a restart makes a hold unknown; witnesses that cannot hold are journaled first; nothing removed automatically from offline-only places | `removal_needs_proof.rs` |
| 6 | The files are enough | The index is the fold of committed facts; it equals, byte for byte, the fold of the journals read back from the places | `files_are_enough.rs` |
| 7 | History survives a restore | Records merge by (number, writer); a shorter journal is a prefix; readings that differ and gaps stop for a person; resuming writes under a new writer past every number seen | `history_survives_restore.rs` |
| 8 | No starvation | One interleaved cycle of classes by their shares, first in first out within a class: an item at position k of a class with share s waits at most ceil((k + 1) / s) × L turns of a cycle of L | `no_starvation.rs` |
| 9 | Every stop is survivable | Wishes are idempotent and given out before they are done; opening merges the journals; old temporary files are cleaned; answers of earlier runs are refused | `every_stop_survivable.rs` |
| 10 | Bounded | Fixed tables and queues sized at start; full queues refuse; scans and fetches instead of holding the archive | `bounded.rs` |
| 11 | Nothing throws | No panics in library code (lints), random commands and bytes in the tests | `nothing_throws.rs` |
| 12 | Keeps working | Every wish has a deadline; failing places are given up per object stay; time never goes back | `keeps_working.rs` |
| 13 | Action faults don't halt | A failed wish is an entry in the step's failures; the step completes | `action_faults_dont_halt.rs` |
| 14 | Atomic | A broken rule of the core's own gives out nothing; the archive opens again from its files | `atomic.rs` |
| 15 | Idempotent | Answers count once; offers are written once | `idempotent.rs` |
| 16 | One step at a time | Records commit in number order; receipts follow commits, whatever the order of answers | `one_step_at_a_time.rs` |

## The waiting bound

With the default shares (new 4, person 2, repair 2, check 1) the cycle has 9 turns. With 8,192 slots
per queue the bound is ceil(8,192 / s) × 9 turns: 18,432 turns for new work and 73,728 for checks.
A turn happens whenever the window has room; how long a turn takes in time depends on how fast the
places answer, and every wish is given up at its deadline (60 s by default). The simulator and
`no_starvation.rs` check the bound in turns after every step and print the longest waits seen.

## What the loss-risk number is

`loss_chance` gives each object's chance of loss within a year, in parts per billion, from the
declared yearly rates of its places and domain nodes and the time since each copy's check;
`nines` shows it. No planning code reads it: `copies_counted_by_domain.rs` runs the same script
with wildly different rates and gets the same wishes.

## Guarantees of smriti-sync

What the comparison and the transfer between two engines promise, and where each is attacked.
Tests are under `crates/smriti-sync/tests/`; the seeded simulation of a slow line with cuts
(`simulation.rs`) checks all of them after every seed. Each was broken once on purpose (see
[deliberate-breaks.md](deliberate-breaks.md)).

| # | Guarantee | How it is kept | Attack file |
|---|---|---|---|
| S1 | The difference is found exactly, or not at all | Rateless IBLT over (id, state) pairs; a cell is pure only with a count of one and its element's keyed 64-bit check; decoded only when every cell taken is empty (every element lies in cell 0); a comparison that cannot decode names nothing | `comparison.rs` |
| S2 | The cost follows the difference, not the archive | Wants start at 4 cells and grow by half of what was taken; both sets are read in passes, never sent | `comparison.rs`, `simulation.rs` |
| S3 | Bounded memory | At most `cells_max` cells and elements per part; past it the id space splits in halves, compared one at a time; the teller keeps one block | `comparison.rs`, `simulation.rs` |
| S4 | Never two sets mixed | Pinned to both snapshot digests; a change starts again under a new session key, so stale frames are ignored | `comparison.rs` |
| S5 | No byte taken unverified | Each piece proves against a BLAKE3 tree root bound to the id, size and piece size before it is written; the whole object must hash (SHA-256) to its id; the sender checks its own reads against its tree | `transfer.rs`, `simulation.rs` |
| S6 | Never the same bytes twice | Only objects the asker does not hold are pulled; verified pieces are never asked again; the sender serves each request number once | `transfer.rs`, `core_loop.rs` |
| S7 | Resumable after a cut | The receiver keeps every verified piece across a cut and asks only for the rest | `transfer.rs` |
| S8 | Nothing throws | Every frame carries a BLAKE3 tag; decoding is checked, never indexed; random and well-tagged garbage frames reach every state machine; every stop is a `SyncStop` with its path forward | `nothing_throws.rs` |
| S9 | Deterministic | No clock, randomness or hash map in the crate; the same sets and frames give the same frames back | `simulation.rs` (`the_same_seed_gives_the_same_bytes`) |
