# When two copies of the history disagree

Every place keeps a copy of the journal, the history of every decision. Most of the time the
copies agree, and an older copy is simply shorter: the newest wins and the engine brings the
short one up to date. Sometimes they really disagree: one place holds a record with other
content than the others, or a record is missing everywhere while later ones depend on it, or a
record is damaged. Then the core stops at opening (guarantee 7: conflicts stop for a person)
and `Engine::open` returns `EngineError::Stopped`.

Resolving it takes three steps, none of which needs the engine running:

1. `conflicts(&config)` lists every disagreement as plain data: an id, its kind in words, the
   record and the records around it, and every place's reading side by side, with when its
   writer wrote it and its facts in words (the object's name from its manifest).
2. `preview(&config, id, &choice)` shows what a choice would do (record files set aside or
   written, objects whose history changes, whether the writer's next record follows the kept
   reading) without writing anything.
3. `resolve(&config, id, &choice, Decider { who, note, at_ms })` carries it out in the journal
   files and records the decision (who, why, when) at every place, in
   `journal-decisions/<id>/<seq>.txt`. Nothing is deleted: every record moved is kept in
   `journal-aside/`. Then `Engine::open` opens as usual.

The id is a hash of the record's number, its writer and its readings, so the same journals
always give the same conflicts, in the same order, with the same ids, and the same decision
writes the same bytes. A wrong id is `ResolveError::NoSuchConflict` (with the open ids); a
choice that does not fit is `ResolveError::ChoiceNotAllowed` (with the allowed ones);
resolving the same conflict again with the same choice does nothing and says so
(`Resolution::already`).

## Kinds and ways forward

The core's merge stops for exactly two reasons, `Stop::Conflict` and `Stop::Gap`;
`possible_kinds` maps each to the kinds below without a wildcard, so a new kind of stop cannot
be added without its kinds. The list is closed (`ConflictKind::ALL`); `choices()` gives the
allowed choices of each, the recommended one first (`recommended()`), and a listed conflict
carries its recommended choice with the place it names.

| Kind | Example | Stops opening | Choices (recommended first) |
|---|---|---|---|
| `CorrectionsDiffer` | One place's record adds a withdrawal, another's a hold of another object | yes | KeepBoth, KeepReading, ResumeAsNewWriter, Defer |
| `CorrectionAgainstCorrection` | Two readings correct the origin of the same object differently | yes | KeepBoth (both in the order written: the later stands), KeepReading, ResumeAsNewWriter, Defer |
| `WithdrawalAgainstLink` | One reading withdraws an object another relinks | yes | KeepBoth, KeepReading, ResumeAsNewWriter, Defer |
| `RemovalAgainstOther` | One reading records a copy removed, the other does not | yes | KeepReading (the reading with fewer removals: a copy thought present is checked again; one thought removed is not), ResumeAsNewWriter, Defer |
| `ObservationsDiffer` | Readings differ in copies stored, checks or their moments | yes | KeepReading (the reading the writer's next record follows), ResumeAsNewWriter, Defer |
| `ChainBreak` | All places agree on a record that does not follow its writer's previous one: two engines wrote under one writer id | yes | ResumeAsNewWriter, Defer |
| `Gap` | A record is missing at every place and later ones depend on it | yes | ResumeAsNewWriter, RestoreFromPlace (an old disk or a copy that still has it), Defer |
| `DamagedEverywhere` | Every reading of a record is cut or edited, and later ones depend on it | yes | ResumeAsNewWriter, RestoreFromPlace, Defer |
| `DamagedTail` | Every reading of the writer's last record is damaged; nothing depends on it | no (the merge leaves it out, and its facts are lost unless restored) | ResumeAsNewWriter, RestoreFromPlace, Defer |
| `DamagedReading` | One place's reading is damaged; the others are sound and agree | no (the merge leaves the damaged reading out) | KeepReading, Defer |

What the choices do:

- **KeepReading(place)**: that place's sound reading becomes the record at every place; the
  others are moved to `journal-aside/`.
- **KeepBoth**: the earliest reading is kept, and the corrections the others add (links,
  withdrawals, holds, releases, approved removals) are given to the archive again at the next
  opening, once, in the order written. Refused if a reading adds any other kind of fact.
- **ResumeAsNewWriter**: the record and everything its writer wrote after it are moved aside,
  kept; the engine writes under a new writer from then on (derived from the old writer and the
  conflict, so every place and run agrees on it). Objects those records accepted are accepted
  again when offered again; their copies are found again by checks and repairs.
- **Defer**: nothing is changed on disk; the record and its writer's later records stay out of
  the merge until decided, and the engine works on everything else under a new writer. The
  conflict stays listed with its decision.
- **RestoreFromPlace(path)**: a sound reading is copied from another place's folder (only
  read), and written at every place.

Not a conflict, by the merge's rule: an older disk's shorter journal (a prefix), and a record
present at some places and not others (shipped by the engine). A damaged file under a name the
engine writes again is moved aside, kept, before the new record is written.

What the core's own `Decision::Resume` does is not used: it lasts one run, and the next
opening meets the same stop again.

## A worked example

Two places' copies of record 2 were edited differently (each resealed with another moment), so
three places hold three different sound readings. Opening stops; `conflicts` lists (this is the
real output of `two_places_edited_differently_are_listed_previewed_resolved_and_reopened`, with
the readings' facts in full):

```text
conflict cf0ff54dcfb63 (ObservationsDiffer): the readings differ in what was stored or checked
  record 2 of writer 77000000
  writer's record before: 1; next: 3; waiting behind it: 5
  choices: keep-reading, resume-as-new-writer, defer; recommended: keep-reading 70000003
  reading at place 70000001: sound, 267 bytes, sha256 ba2722d5, written at 1800000000206 ms
    - accepted of source-00/group-000000/item-0000.dat
    - copy stored of source-00/group-000000/item-0000.dat at place 70000001
  reading at place 70000002: sound, 267 bytes, sha256 608bc9d6, written at 1800000000207 ms
    - accepted of source-00/group-000000/item-0000.dat
    - copy stored of source-00/group-000000/item-0000.dat at place 70000001
  reading at place 70000003: sound, 267 bytes, sha256 1c064dc0, written at 1800000000205 ms
    - accepted of source-00/group-000000/item-0000.dat
    - copy stored of source-00/group-000000/item-0000.dat at place 70000001
```

The previews show why place 3 is recommended:

```text
preview of keep-reading for conflict cf0ff54dcfb63:
  set aside (kept): record 2 at place 70000002
  set aside (kept): record 2 at place 70000003
  write the kept reading: record 2 at place 70000002
  write the kept reading: record 2 at place 70000003
  objects whose history changes: 0
  the writer's next record does NOT follow the kept reading: a new conflict will be listed there
preview of keep-reading for conflict cf0ff54dcfb63:
  set aside (kept): record 2 at place 70000001
  set aside (kept): record 2 at place 70000002
  write the kept reading: record 2 at place 70000001
  write the kept reading: record 2 at place 70000002
  objects whose history changes: 0
  the writer's next record follows the kept reading
```

Resolving with `KeepReading(place 3)`, by a named person with a note, writes the reading at the
two other places (their readings kept aside), records the decision at all three, and the engine
opens to the same index, byte for byte, as before the edits.

Keeping both corrections (`keeping_both_gives_the_other_readings_corrections_again`):

```text
conflict c7c7ad35c1ee9 (CorrectionsDiffer): the readings differ only by corrections that can all stand
  ...
  reading at place 70000001: sound, 300 bytes, sha256 e0b425ba, written at 1800000000146 ms
    - withdrawal of source-00/group-000000/item-0003.dat
  reading at place 70000002: sound, 300 bytes, sha256 46f18586, written at 1800000000147 ms
    - hold of source-00/group-000004/item-0001.dat
  reading at place 70000003: sound, 267 bytes, sha256 4887f3a3, written at 1800000000145 ms
preview of keep-both for conflict c7c7ad35c1ee9:
  ...
  given again: withdrawal of source-00/group-000000/item-0003.dat
  given again: hold of source-00/group-000004/item-0001.dat
  the writer's next record follows the kept reading
```

(the facts common to all three readings are left out here.)
