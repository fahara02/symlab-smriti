# What the first user's archive looks like today (neutral)

The first user already keeps an archive in a fixed tree. Smriti must adopt it as it is: without moving, renaming or
rewriting a single file, and with the tree's own manifests read as they are. This note records that tree and the
lessons behind the brief, in neutral words. Names in angle brackets are placeholders.

## The tree

```
<root>/
  <source>/<group>/<file>              one original object, bytes exactly as received
  <source>/<group>/<file>.<sidecar>.json  its manifest: identity, sizes, two hashes (whole file, and a hash over
                                       the meaningful content), who sent it, when it was received
  _incoming/<batch>/...                a pick-up place: a folder with a manifest starts an intake; without one,
                                       nothing happens
  _journal/YYYY-MM-DD.jsonl            proposed: decisions made later, one per line, append-only
  _status/                             small status files written by helpers
  _bin/                                helper programs kept on the share (the small box mounts /tmp noexec)
```

- `<source>` is the machine or place that sent the object; `<group>` is the natural group the object belongs to
  (a set of objects made together). The engine needs no meaning for either: they are two levels of folders.
- A content hash is known from the sender for every object, and is kept forever.
- An index (an embedded database) exists today but is rebuildable from files and manifests alone.
- Scans run every few minutes and fully once a week.

## Places in use

| Place | Facts that matter to the engine |
|---|---|
| A fast server store | object storage on the server; the place new objects arrive first |
| A small NAS | ARM, 1 GB of memory, two disks striped WITHOUT a mirror, no snapshots; Btrfs; reached over SMB 3 from another machine |
| Portable disks | a copy of the tree, made by hand or weekly, with its own label; read-only once adopted |
| A cloud object store | S3-compatible, built but switched off |
| An originals-keep folder | read-only copies of originals that were replaced elsewhere; on the same disk as the server store, so it never counts as an independent copy |

## Measured facts

- Reflink (`FICLONE`) works ON the NAS's own file system, within a share and across shares (shared bytes equal the
  file, exclusive zero). It does NOT work over the SMB mount: `FICLONE` is refused, and `copy_file_range` makes a full
  copy on the far side. So anything that clones must run on the box that owns the file system, and a refused clone must
  stop with a reason, never fall back to copying.
- A helper building a second folder tree by reflink on the NAS: 200 files, 901 MiB, zero extra space, 8.6 s, peak
  memory 10 MiB; resumes after SIGKILL; refuses path tricks; never writes into the original tree.
- The same helper needed about 64 MB of memory at 40,000 to 50,000 files: memory must be bounded by streaming per
  group, not by holding the whole tree.
- A static aarch64 program of about 3 MB runs on the box.

## Rules the first user already follows (the engine must keep them)

- An existing file with other bytes is a mismatch, never replaced.
- A copy that cannot be seen because its whole place is unreachable is "place away", not "missing".
- A copy marked missing is revived only by a newer check, never by an older report.
- A place counts as redundant only when its build is known to be redundant; unknown means not redundant. One place is
  one copy, whatever is inside it.
- Nothing is removed unless two other checked copies in independent places exist, each checked within a day, and for
  the most important places also a checked portable copy.
- A correction never rewrites or removes the original: it adds a derived object, retires the old one (hidden, bytes
  kept), and records old → new with who, when and why; undo is a new record.
- The proposed journal: one record per decision, numbered without gaps per tenant, with actor, kind, objects (with
  their content hashes), old and new values, a required reason, the previous record's hash, its own hash and a
  signature. Rebuild order: scan files and hash; gather the journal from every copy at hand; join by number; check chain
  and signatures; two different records with one number stops for a person; apply in order; a gap holds everything after
  it for a person; the newest journal found anywhere wins over an old disk's.

## Lessons behind the guarantees (from the brief)

| What went wrong | Guarantee that answers it |
|---|---|
| 108 originals had one copy for weeks and nothing said so | 1 no silent loss, 4 copies counted by what fails together, and loss risk shown |
| 661 originals were replaced by smaller versions; the true ones survived by luck | 3 the original is never replaced |
| A striped box counted as safe | 4 copies counted by what can fail together |
| A retry queue starved its oldest entries for 18 days while the display was green | 8 no starvation, with a stated bound |
| Copying over a slow line sent the same bytes twice | sync never sends the same bytes twice |
| A later correction would be lost when an old disk is restored | 7 history survives a restore |
