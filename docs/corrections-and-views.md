# Corrections, the anchored head, views and the share lock

What is built, how to call it, and what each call can answer. Requirements are in
[requirements.md](requirements.md) (`REQ-CORR`, `REQ-HEAD`, `REQ-VIEW`, `REQ-LOCK`); the breaks
that proved the tests are in [deliberate-breaks.md](deliberate-breaks.md).

## Corrections (smriti-core, smriti-engine)

A person says that object B supersedes object A.

- The link is kept both ways: A's `ObjectRecord::superseded_by` is `Some(B)`, B's
  `ObjectRecord::supersedes` holds A (sorted). `ObjectRecord::is_current()` is false for a
  retired or withdrawn object.
- A is retired: hidden from views, and nothing else. Its copies stay, are checked and repaired as
  before, and are removed only by the usual removal with proof, when its own retention ends.
  The correction gives no wish (guarantee 3: retiring the old only hides it).
- The correction is one journal fact, `Fact::Corrected(Correction)` (tag 30), with who decided
  and why; the record carries the writer's moment. It travels with every copy of the journal, so
  it holds after a restore (guarantee 7) and after a rebuild from the files (guarantee 6).
- The first correction of an object stands. The engine refuses a second, and refuses to name a
  retired object as a successor, so no chain of corrections can loop.
- A person may revoke the correction that stands (`Engine::revoke_correction`, the fact
  `Fact::CorrectionRevoked`, tag 31, with who and why): the retired object is current again and
  may be corrected anew (A to B, undone, A to C). A revocation naming another successor than the
  one standing is refused (`CorrectionRefusal::NotStanding`). Both facts stay in the journal, so
  the history of who decided what is kept, and an old copy of a journal put back changes nothing.

```rust
// smriti-core
pub struct Correction { pub retired: ObjectId, pub by: ObjectId, pub who: String, pub why: String }
impl Correction { pub fn check(&self) -> Result<(), CorrectionProblem>; }
pub enum CorrectionProblem { SameObject, NoWho, WhoTooLong, NoWhy, WhyTooLong }
pub enum Command { /* … */ Correct(Correction) }
pub enum Refused { /* … */ Correction(CorrectionProblem) }
pub enum Fact { /* … */ Corrected(Correction) }
impl Fact { pub fn also_about(&self) -> Option<ObjectId>; pub fn concerns(&self, o: ObjectId) -> bool; }
pub const CORRECTION_WHO_BYTES_MAX: u64 = 128;
pub const CORRECTION_WHY_BYTES_MAX: u64 = 1_024;
pub const SUPERSEDES_MAX: u64 = 256;

// smriti-engine
impl Engine { pub fn correct(&mut self, correction: Correction) -> Result<Answer, EngineError>; }
pub enum CorrectionRefusal {
    UnknownRetired(ObjectId), UnknownSuccessor(ObjectId),
    AlreadyRetired { retired: ObjectId, by: ObjectId },
    SuccessorRetired { successor: ObjectId, by: ObjectId },
    SuccessorFull(ObjectId),
}
// EngineError::Correction(CorrectionRefusal)
```

An index folds a fact into the record of `fact.object()` and, for a correction, of
`fact.also_about()` too. Every fold (the engine's index, the rebuild, the simulator's index) does
both, so the live and rebuilt indexes stay equal byte for byte.

## The anchored journal head (smriti-engine)

The journal travels with the places; a place can be restored from an old disk, or swapped for
another archive's. The head is anchored outside: a small file at a path the host chooses, beside
the archive and on none of its places, with the newest record's number, writer and hash:

```
smriti-journal-head 1
number 42
writer 77000000000000000000000000000001
hash 3f…(64 hex digits)
```

It is replaced whole (written beside, flushed, renamed) after every commit, so a crash leaves the
journal ahead of the head, never behind. `Engine::open_anchored` compares before anything is
written:

| What the files show | Answer | Choices |
|---|---|---|
| No head file, no journal | opens (`Fresh`) | |
| Newest record is the anchored one | opens (`Matches`) | |
| Anchored record there, newer ones after it | opens (`Ahead`); the head catches up | |
| A journal, no head file | `HeadMissing { journal }` | `RestoreHeadFile`, `AcceptJournal` |
| A head file that cannot be read | `HeadUnreadable { journal }` | `RestoreHeadFile`, `AcceptJournal` |
| The journal ends before the anchored record | `JournalBehind { head, journal }` | `RestoreJournal`, `OpenOtherArchive`, `AcceptJournal` |
| Newer records, but the anchored one is gone | `RecordMissing { head, journal }` | `RestoreJournal`, `AcceptJournal` |
| The anchored number and writer with another hash | `DifferentChain { head, found }` | `RestoreJournal`, `OpenOtherArchive`, `AcceptJournal` |

`resolve_head` carries out a person's choice: it refuses a choice the situation does not allow
(`HeadChoiceNotAllowed`) and a situation the files no longer show (`HeadChanged`).
`AcceptJournal` re-anchors the head at the journal's newest record (or removes the head file for
an empty journal); the other choices change nothing and answer `DoThenOpen(choice)`.

```rust
impl Engine {
    pub fn open_anchored(config: &EngineConfig, clock: Box<dyn HostClock>, head: &Path)
        -> Result<Engine, EngineError>;
}
pub fn check_head(places: &[PlaceSpec], file: &HeadFile) -> Result<HeadStanding, EngineError>;
pub fn resolve_head(places: &[PlaceSpec], file: &HeadFile, seen: &HeadSituation, choice: HeadChoice)
    -> Result<HeadResolution, EngineError>;
pub enum HeadStanding { Fresh, Matches(HeadMark), Ahead { head: HeadMark, journal: HeadMark } }
pub enum HeadSituation {
    HeadMissing { journal: HeadMark }, HeadUnreadable { journal: Option<HeadMark> },
    JournalBehind { head: HeadMark, journal: Option<HeadMark> },
    RecordMissing { head: HeadMark, journal: HeadMark },
    DifferentChain { head: HeadMark, found: RecordHash },
}
impl HeadSituation { pub fn choices(&self) -> &'static [HeadChoice]; }
pub enum HeadChoice { RestoreJournal, RestoreHeadFile, OpenOtherArchive, AcceptJournal }
pub enum HeadResolution { ReAnchored(Option<HeadMark>), DoThenOpen(HeadChoice) }
pub struct HeadMark { pub number: RecordNo, pub writer: PlaceId, pub hash: RecordHash }
pub struct HeadFile; // new(path), path(), exists(), read() -> HeadRead, write(&HeadMark), remove()
pub enum HeadRead { Absent, Unreadable, Mark(HeadMark) }
// EngineError::Head(Box<HeadSituation>)
// EngineError::HeadChoiceNotAllowed { situation: Box<HeadSituation>, choice: HeadChoice }
// EngineError::HeadChanged { seen: Box<HeadSituation>, now: Option<Box<HeadSituation>> }
```

For a command line: print the situation and its choices, take the person's choice, call
`resolve_head`, then open again. For a control API: the same three calls, the situation and its
choices as data.

## People's views (smriti-views)

A view is a folder tree for people: reflink clones of the current objects at one place, named by
a rule. It never counts as a copy and cannot change the original (a reflink is copy-on-write).
Hard links are never made.

- Shown: objects that are current (not retired, not withdrawn) and verified at the place.
- Hidden and counted: retired objects, withdrawn objects, objects with no verified copy there.
- Counted and reported with examples, never shown: copies at the place that the journal does not
  account for (their accept or correction record is missing).
- A refused reflink stops the build with `ReflinkRefused { object, reason, os_code }`. A full copy
  stands in only when a person allowed it (`CopyPermission::CopyAllowed`), only for refusals of
  the file system itself, and is counted apart.
- A place with no journal record but signs of one (head file, journal folder, object folders,
  objects in the index) stops with `JournalMissing { signs }`: a view is never built from bare
  files.
- Rebuilt atomically: a new tree under `.trees/<generation>`, then the share lock is confirmed,
  then a new link is renamed over `current`. On any error the new tree is removed and `current`
  is as it was; after a switch the old tree is removed.

Naming rules: `OriginalNames` (the first name people gave the object, else origin and id),
`Labels { keys }` (one folder per key's value, from a host-given `LabelSource`; the file keeps the
last part of its original name), `ObjectIds`. Names are made safe and unique; an unusable name lies
under `_unnamed/<id>`.

```rust
pub fn rebuild_view(spec: &ViewSpec<'_>, source: &ViewSource<'_>, lock: &mut ShareLock)
    -> Result<ViewReport, ViewError>;
pub struct ViewSpec<'a> { pub root: &'a Path, pub naming: NamingRule,
    pub copying: CopyPermission, pub labels: Option<&'a dyn LabelSource> }
pub struct ViewSource<'a> { pub place: &'a FolderPlace, pub index: &'a Index,
    pub head: Option<&'a HeadFile> }
pub enum NamingRule { OriginalNames, Labels { keys: Vec<String> }, ObjectIds }
pub trait LabelSource { fn labels(&self, object: ObjectId) -> Vec<(String, String)>; }
pub enum CopyPermission { ReflinkOnly, CopyAllowed }
pub struct ViewReport { pub generation: u64, pub shown: u64, pub cloned: u64, pub copied: u64,
    pub retired_hidden: u64, pub withdrawn_hidden: u64, pub not_here: u64,
    pub unaccounted: u64, pub unaccounted_examples: Vec<String>,
    pub suffixed: u64, pub unnamed: u64 }
pub enum ViewError { JournalMissing { signs: Vec<JournalSign> },
    ReflinkRefused { object: ObjectId, reason: CloneRefusal, os_code: Option<i32> },
    NoLabels, Lock(LockError), Place(PlaceError), Layout(LayoutError), Index(DecodeError),
    NotOnThisPlatform, Io { operation: &'static str, error: io::Error } }
pub enum JournalSign { HeadFile, JournalFolder, ObjectFolders, IndexObjects }
pub fn current_generation(root: &Path) -> Result<Option<u64>, ViewError>;
```

## The share lock (smriti-views)

One engine at a time changes the views on a shared folder.

- `.smriti-share-lock` is created with a no-replace create (`O_EXCL`), holding host, run,
  renewal count and the holder's local moment (for people only).
- It is renewed every `renew_every` (default 10 s).
- It is taken over when not renewed for `stale_after` (default 60 s), judged by the share's own
  clock: the lock file's modification time against that of a probe file just written on the same
  share. No host's wall clock is read. A taker first creates a takeover guard
  (`.smriti-share-lock.takeover`, no-replace create); holding it, it reads the lock again,
  removes it only if it still holds the very bytes judged stale (a renewal changes them), and
  creates its own lock, again only if none exists. Of two takers only one create succeeds, and
  no taker removes a fresh lock. A guard left by a taker that stopped is cleared once stale by
  the share's clock (moved aside, read again, put back if it is not the one judged).
- A first version renamed the stale lock aside and put it back when it was not the one judged;
  the stale-race test caught the gap that left the folder briefly without a lock, so a third
  engine could create one while the first believed it had taken over. The guard closes it.
- It is confirmed (ours, not stale by the share's clock, renewed) before every switch.

```rust
impl ShareLock {
    pub fn new(folder: &Path, owner: LockOwner, timing: LockTiming, clock: Box<dyn HostClock + Send>)
        -> Result<ShareLock, LockError>;
    pub fn acquire(&mut self) -> Result<LockOutcome, LockError>;
    pub fn renew(&mut self) -> Result<(), LockError>;
    pub fn renew_if_due(&mut self) -> Result<bool, LockError>;
    pub fn confirm(&mut self) -> Result<(), LockError>;
    pub fn release(&mut self) -> Result<(), LockError>;
    pub fn is_held(&self) -> bool;
    pub fn folder(&self) -> &Path;
}
pub struct LockOwner { pub host: String, pub run: String }
pub struct LockTiming { pub renew_every: Duration, pub stale_after: Duration } // Default: 10 s, 60 s
pub enum LockOutcome { Held, TakenOverStale { previous: Holder },
    HeldByOther { host: Option<String>, age: Duration } }
pub enum Holder { Known(LockHolder), Unreadable }
pub struct LockHolder { pub host: String, pub run: String, pub renewed: u64, pub written_ms: u64 }
pub enum LockError { BadOwner, NotHeld, Lost { now: Option<Holder> }, Stale { age: Duration },
    Contended, Io { operation: &'static str, error: io::Error } }
```

`HeldByOther.host` is `None` when the lock file cannot be read (being written, or torn by a power
cut); a torn lock is taken over like any other once stale.

**Share setup.** Clients must not cache the lock's files. With Samba, set
`veto oplock files = /.smriti-share-*/` on the share. Measured on one Samba folder used from its
own disk and through a CIFS mount (vers=3.0, `cache=strict`, the default) at once: without the
setting, the mount kept a leased, cached copy of the lock file, a renewal written on the disk did
not break the lease, and the mount's side took over a live lock after four seconds; with it,
30 rounds of two holders at once gave exactly one winner each, a live holder renewing for six
seconds was never taken over, and a killed holder was taken over from either side
(`share_two_sided.rs`, renewed every 1 s, stale after 4 s).

What the lock cannot close: between the confirmation and the rename of the link, a few system
calls, another engine could take the lock only if ours had gone unrenewed for `stale_after`. A
holder renews every `renew_every`, six times inside the default stale time.
