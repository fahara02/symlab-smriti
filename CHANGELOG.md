# Changelog

## Unreleased

### Removable volumes (smriti-store, smriti-engine)

- `RemovablePlace`: a removable volume as a place, with the folder place's create-only recipe,
  a label (volume id, archive, first-written time, declared media life) and a manifest of every
  file (size, SHA-256), both versioned with one byte form; it passes the contract suite.
- `recognise`: a mounted volume read without writing, as `Ours`, `Unknown`, `OtherArchive` or
  `OursWithDifferences { missing, extra, changed }`.
- Engine: `PlaceSpec::removable` and `VolumeSpec`; `attach_volume` (recognise, check the copies
  read-only, then attach and run what waits), `detach_volume` (away, never missing),
  `label_volume` (a person's decision for a blank volume), `check_renewals`, `volume_age`,
  `volume_check`, `copy_doubted` and `take_volume_events`.
- smriti-core: `Command::CheckPlace(place)`, a person's request to check every copy at a place
  now. Each copy read before the request falls due; a scan in the new `ScanOrder::Place` order
  brings the objects in as a person's requests, under the scheduler's bound, and the ordinary
  check path records what is damaged or missing. `place_check_due` gives the index the rule.
  `attach_volume` sends it after recognition.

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
