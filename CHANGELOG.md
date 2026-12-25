# Changelog

## Unreleased

### Corrections, the anchored head, views and the share lock

- smriti-core: `Command::Correct(Correction)` records that one object supersedes another, with
  who and why, as `Fact::Corrected` (tag 30). The link is kept both ways (`superseded_by`,
  `supersedes`); the retired object is only hidden (`ObjectRecord::is_current`), never removed by
  it. Corrections are in the simulator's mix.
- smriti-engine: `Engine::correct` with typed `CorrectionRefusal`s from the index;
  `Engine::open_anchored` with a head file outside the places, written after every commit, and
  `check_head` / `resolve_head` with a closed set of `HeadSituation`s and their `HeadChoice`s.
- smriti-views (new): `rebuild_view` builds a people's tree of reflink clones of current objects,
  named by a rule, switched in atomically; `ShareLock` guards a shared folder, judged by the
  share's own clock. See [docs/corrections-and-views.md](docs/corrections-and-views.md).
### smriti-sync 0.1.0 (first code, not released)

- Comparison of two engines' (object id, state) pairs by rateless IBLT (integer-only walk), sans
  IO: the asker wants coded cells until the difference decodes, about 1.35 to 1.7 cells per
  difference; both sets are read in passes; a difference past the budget splits the id space;
  pinned to both snapshots.
- Transfer of missing objects in BLAKE3-verified pieces with a proof per piece, written in order,
  each object accepted only when its whole SHA-256 is its id; resumable after a cut; a request is
  served once.
- Frames with a BLAKE3 tag and a strict decoder.
- smriti-core: `Command::Compare`, the `Compare` and `Pull` wishes, the `Compared` answer and
  event, and `compare_entry` (additive).

### smriti-core 0.1.0 (first code, not released)

- The archive as a pure state machine: `Archive::open(settings, chain_hash, now, epoch)` and
  `Archive::step(now, command) -> Step` with numbered events, wishes with deadlines and the next
  deadline.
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
- Attack tests for sixteen guarantees, each broken once on purpose; a seeded simulator.
