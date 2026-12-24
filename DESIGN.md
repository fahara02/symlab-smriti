# Symlab Smriti: design

Smriti ("what is remembered") keeps files safe for decades across places that each fail. It is the counterpart of
Symlab Shruti ("what is heard") and is built the same way: a pure core that decides, edges that do, and a seeded
simulator that attacks every promise. This page is the plan before any code. Sources and rejected alternatives are in
[RESEARCH.md](RESEARCH.md).

## Words

| Word | Meaning |
|---|---|
| Object | Bytes accepted once, named by their content (SHA-256), never changed. Its manifest says size, hashes, origin, logical names, and the object it was derived from, if any. |
| Place | Somewhere copies live: a folder, an object store bucket, a removable volume. Known by the UUID written on it, never by its path. |
| Domain | What fails together, declared by a person as a tree: site / device / volume. A place sits at one leaf. |
| Copy | One object at one place, with a state: `listed`, `verified@t`, `damaged`, `missing`, `away` (its place is not reachable), `removed` (by a recorded decision). |
| Journal | The append-only, hash-chained record of every decision: accepted, derived, linked, corrected, withdrawn, held, released, removed. It travels with every copy of the archive. |
| Wish | Something the core asks the world to do: write, read, hash, list, hold, remove, clone, compare. |

## Shape

```
              commands (time, answers to wishes, people's decisions)
                                 │
                       ┌─────────▼─────────┐
                       │    smriti-core    │  pure: no clock, thread, I/O, unsafe, dependency
                       │ objects · copies  │  same commands → same events, byte for byte
                       │ places · domains  │
                       │ journal · plans   │
                       └─────────┬─────────┘
                    events, wishes, next deadline
          ┌──────────────┬───────┴───────┬───────────────┐
    smriti-layout   smriti-store    smriti-sync      smriti-cli / daemon, smriti-ffi
    how files lie   places: folder,  compare and      one static program; a C interface
    (native, or an  object store,    move between     for Go and others
    adopted tree)   removable        two engines
```

| Crate | Content |
|---|---|
| `smriti-core` | The state machine. Every decision is here; every promise is tested here first. |
| `smriti-layout` | Where objects, manifests and the journal lie on a place. The native layout is OCFL's hashed folders (`sha256`, 3×3). An adopted layout reads an existing tree and its own manifests in place, moving and renaming nothing. |
| `smriti-store` | One small interface (`put_new`, `get`, `head`, `list`, `hold`, `remove`, `clone`, `probe`) and one contract suite every place must pass. Folder (fsync, no-replace rename, directory fsync, reflink), S3-compatible (conditional create, capabilities probed), removable volume. |
| `smriti-sync` | Comparison by rateless IBLT over (id, state) pairs, transfer resumable and verified by BLAKE3/Bao, never the same bytes twice. |
| `smriti-cli` | A single static program for Linux x86-64 and aarch64 and for Windows; also the daemon. |
| `smriti-ffi` | A small C interface over the daemon's operations. |
| `smriti-sim` | The simulator: seeded decades of failures in minutes. |

## The core

`Archive::step(now, command) -> Step`, as in Shruti: numbered events, wishes with deadlines, and the next deadline. It
never throws, never blocks, and stays within fixed budgets set at start.

**Commands:**
- Accept an object, or derive one from another.
- Answers to wishes: written, read, hash, listed, held, removed, cloned, compared, failed.
- A person's decisions: approve a removal, correct a link, withdraw, hold, release.
- Place changes: attached, away, declared.
- A tick.

**Wishes:**
- Write a new file at a place (never over one).
- Read and hash a copy.
- List a place.
- Ask a place to hold a copy until a deadline.
- Remove a copy before a deadline.
- Clone into a view.
- Compare with another engine.
- Forget a wish.

**State held:**
- Per object: its manifest digest and copies.
- Per place: its domain path, capabilities, last full check, and error history.
- The journal head.
- The queues.

All of it is in fixed-size tables, with a stated capacity. At capacity, new work is refused with a typed answer.

## Guarantees: how each is kept and attacked

| # | Guarantee | Mechanism | Attack test (and the deliberate break) |
|---|---|---|---|
| 1 | No silent loss | Every accepted object has an entry until a recorded decision removes it; tombstones are permanent; a copy's state changes only by an event; "away" is never "missing"; a missing copy is revived only by a newer check | Delete, rename, damage and hide files at random; after every step the tally (present + missing + damaged + removed-by-decision) equals the accepted count. Break: drop an entry on `missing` |
| 2 | Accepted means durable | The receipt event follows only: temp written → fsync → no-replace rename (or `If-None-Match: *`) → directory fsync → read back and hash → journal record committed. An fsync error makes the content unknown: rewrite from source | Crash at every step of the recipe, lose unflushed writes, fail fsync; no receipt exists for bytes that are not durable. Break: give the receipt after the rename |
| 3 | The original is never replaced | Places have no overwrite in their interface; an existing name with other bytes is a mismatch; a derived object is new, linked to its origin, and retiring the old only hides it | A smaller version arrives under the same name, a tool tries to replace; the original's bytes and hash never change. Break: allow `put` over an existing name |
| 4 | Copies counted by what fails together | A copy counts once per distinct domain node at the policy's level, and only if verified within its place's maximum age; reflinks, striped volumes and two folders on one disk share a node; unknown redundancy is none | Declare tricky trees (two folders, one disk; a striped box; a view); the count never exceeds distinct nodes. Break: count folders |
| 5 | Removal needs proof | A removal needs: a person's recorded approval; enough other copies at distinct nodes, each verified within the maximum age; holds granted by those places until a deadline; and a removal that fails if run after the deadline. A place that cannot hold (offline, a plain folder) counts only with a fresh check and a journal record that it is not being removed; removal from an offline-only place is never automatic | Remove while another copy is quietly damaged, while a hold expires, while two removals race; never fewer than the rule. Break: skip the hold |
| 6 | The files are enough | The index is a cache; its canonical encoding is rebuilt from objects, manifests and journal; adopted trees keep their own manifests | After every simulated run, rebuild from the files alone and compare bytes with the live index. Break: keep one fact only in the index |
| 7 | History survives a restore | Corrections, links, withdrawals and removals live only in the journal, which every copy carries. Journals from all places at hand are merged by (record number, place id): conflicts stop for a person, a gap holds what follows, the newest journal wins over an old disk's | Restore an old disk after corrections; the corrections hold. Edit a line, remove a line, cut power during an append. Break: apply an old disk's state |
| 8 | No starvation | One scheduler with classes (new work, a person's request, repair, routine check, sync) and a stated bound: every item gets its turn within `B` of waiting, whatever new work arrives; new work goes first only within a share that leaves room for the oldest | A stream of new work for simulated months; the oldest wait never exceeds `B`, and it is shown. Break: strict priority |
| 9 | Every stop is survivable | Every wish is idempotent and recorded before it is done; restart replays the journal and the index rebuild; half-written temp files are found and removed only if no receipt names them | Kill at every step, fill the disk, unmount mid-write, tear writes; after restart all guarantees hold. Break: write the receipt before the journal |
| 10 | Bounded | Fixed tables and queues sized at start; streaming per group when listing or comparing; no growth with the archive size beyond the index file on disk | Run a million-object archive in the simulator with a 64 MB budget; adopt a 100,000-file tree on the ARM box under 64 MB. Break: hold a listing in memory |

The six family guarantees hold as in Shruti: nothing throws, keeps working, action faults don't halt, atomic,
idempotent, one step at a time.

## New, if it survives measurement

1. **Loss risk as a number.** Each place has a yearly failure rate (declared, then corrected by its error history), a
   latent-damage rate, and a maximum check age. Each object's chance of loss in the next year comes from its copies,
   treating shared domains as common shocks, with exact enumeration over its few copies, in fixed-point arithmetic.
   It is shown as "nines" per object, and as expected bytes lost per year for the archive. The planner picks the
   action ("check this copy" or "make a copy there") that removes the most risk per unit of cost, within the
   no-starvation bound. The first user's lesson (108 objects alone for weeks) becomes a red number on day one.
2. **Comparing two places in kilobytes.** Each place keeps a sorted index of (object id, state) as a hash-prefix
   tree of small signed files. Two engines compare by rateless IBLT streamed until it decodes, pinned to a snapshot
   root, so a cut line resumes where it was. When nearly everything differs, they send the plain list instead. Bytes
   move as BLAKE3/Bao-verified ranges; a range already received is never asked again.
3. **Disks that repair themselves.** On a removable volume, Reed-Solomon parity (`reed-solomon-simd`, 64 KiB blocks,
   1–2 % overhead) sits beside each pack of files, never edited. When the disk is attached, damaged blocks are repaired
   in place without a second copy. Parity lowers the place's damage rate in the risk number. It never counts as a copy.
4. **Views without double space.** Other folder trees, for people, built by reflink on the machine that owns the file
   system. A refused clone stops with a reason and never falls back to copying. Views are rebuilt at any time from
   manifests and the journal, never count as a copy, and cannot change the original, because a reflink is
   copy-on-write. Hard links are refused.
5. **A restore drill as a function.** It draws a sample from a seed (weighted by risk, plus uniform), rebuilds it at
   another place from the archive and the recovery kit alone, compares, and writes a signed record (ed25519, minisign
   format). Anyone can repeat the same drill from the record and the seed.
6. **Simulated decades.** Event-driven time with seeded faults:
   - disks: failure, latent sectors, silent corruption, torn and misdirected writes, lost fsync;
   - power cuts;
   - clocks: wrong, jumping, going back;
   - people: removing by hand, restoring an old disk, renaming a folder;
   - accounts: lost keys.

   Varied fault mixes per seed, and a fault atlas that never destroys every copy unless the test asks. A failure prints
   its seed and shrinks to the shortest run.

## Adopting the first user's tree

The adapter reads `<root>/<source>/<group>/<file>` with a JSON manifest beside each file. It never moves or renames
a file, takes the sender's hash as the object's identity, and treats `_incoming/` as a pick-up place and `_journal/`
as the journal (records keep their own fields, wrapped in Smriti's chain). The adapter is configuration plus one
manifest reader. What the files mean stays outside the library. The first goal is to win on the same attack tests as the
service the first user runs today, before it replaces anything.

## Budgets

| Resource | Bound |
|---|---|
| Memory | under 64 MB on a 1 GB ARM box for a 100,000-file archive; the core's tables sized at start |
| Open files | a fixed number per place, set at start |
| Queues | fixed length per class; full means a typed refusal, never growth |
| Waiting | every queued item served within `B`, stated per class |

## Order of work

1. `smriti-core` and `smriti-sim`, one attack test file per guarantee, each guarantee broken once on purpose.
2. `smriti-store` (folder with reflink) and `smriti-layout` with adoption and rebuild from files, run against an
   invented tree of 100,000 files, then on aarch64.
3. `smriti-sync` with the comparison, over a slow line with cuts.
4. `smriti-cli`, `smriti-ffi`, and the README, with measured numbers only.

## Rules

The same as Shruti:
- Code standard: functions of at most 40 lines; no `unwrap`, indexing or unchecked arithmetic; no recursion.
- Numbered requirements traced to tests, and deviations listed.
- Invented data only; neutral words.
- Commits as fahara02 only; no remote until the owner says yes.
- Nothing built on the laptop; builds run on the build machines.

## Open questions for review

- **Removal domains.** Which domain level must removal proof span by default, for example "at least two devices and
  one off-site"? And may a collection set its own?
- **Hashes.** SHA-256 alone, or with BLAKE3? To be measured on the ARM box.
- **The journal under the first user.** The service they run today proposes its own journal record. Smriti can wrap
  those records in its chain as they are, or replace them. Wrapping keeps both working during the change.
- **Encryption** is per place and off by default. Is that right for the object store, and where is the key kept?
