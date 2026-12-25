# Changelog

## Unreleased

### Governance: placement policy, holds, retention, removal flows

- Placement policy as journaled facts: ordered rules of a label selector and a target (copies per
  domain level and medium, offline and off-site minimums, retention, a place to leave from a
  moment on); protective rules win; guarantee 5's floor is never lowered.
- Dry runs of any command set: counts, bytes, the objects left out with closed reasons and the
  3-2-1 picture before and after, with no effect.
- Named holds on objects or selectors, set and released by a person with a reason; retention ends
  per object; the due list.
- Removal at the end of retention (everywhere) and leaving a place, with distinct approvers,
  refused while a copy is unreachable unless a person decides; ed25519 removal certificates,
  journaled forever and verified offline (`smriti-engine` now depends on `ed25519-dalek`).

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
