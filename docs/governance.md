# Governance: placement policy, holds, retention and removal flows

What a person decides about what is kept where, for how long, and when it goes. Everything here is
a journaled fact, so the files alone rebuild it (guarantee 6), and nothing here can weaken
guarantee 5: the floor of a removal is applied over every rule.

## Words

| Word | Meaning |
|---|---|
| Label selector | Which objects a rule or a hold is about: an AND of terms `key = value` and `key exists` over the object's labels. No terms: every object. Defined once in `smriti-core` (`LabelSelector`, `LabelTerm`, `Labels`); the labels themselves come from the attributes work through the `LabelLookup` trait. |
| Placement rule | A selector and a target: copies wanted per domain level and medium, minimum offline and off-site copies, a retention, and a place to leave from a moment on. A **protective** rule may not leave a place, and while it matches an object nothing is removed from it. |
| Policy | The ordered rules and `approvers_min`, the distinct approvers every removal needs (at least one). Copies wanted are the most any matching rule wants; the first matching rule gives the retention and the place to leave. |
| Medium | The kind of medium a place is on, and whether it is offline. Described by the attributes work (`PlaceAttributes`); governance reads them only through the `PlaceMedia` trait (`media(place)`, `offline(place)`). `MediaKind` here is an exact copy of the attributes' enum, dropped at the merge. Until then the engine uses `DeclaredMedia`: every medium `Unknown` (counts as no medium), offline = declared offline-only. |
| Named hold | A hold by name on one object or on a selector, set and released by a person with a reason. It refuses authorization, and a removal wish for a held object is refused at the last moment. |
| Retention end | A moment on the calendar (`CalendarMs`, milliseconds since 1970 UTC, given by the host) when an object's retention ends: set by a person, or by the first matching rule when the policy is applied. |
| Removal authorization | A removal that passed every check: the cause (end of retention, or leaving a place), the places, the copies left and why, the distinct approvers, a person's decision about unreachable copies, the moment. |
| Certificate | The deterministic record of a finished removal, signed with ed25519 by the host's key, journaled and kept in the object's record forever. |

## The unreachable-copy setting

`allow_unreachable_override` starts **false**, the safe side. While it is false, a removal that
asks to go on without an unreachable copy (`RemovalAsk::unreachable_override`) refuses the whole
command set with `GovernError::OverrideNotAllowed`, in a dry run too. A person changes it with
`GovernanceCommand::SetUnreachableOverride { allowed, by, reason }`, journaled as
`GovernanceFact::OverrideSetting`; status reads it from
`engine.governance().allow_unreachable_override()`.

## Settings (changed live)

Every limit and threshold is a named setting with a default and a range
(`GovernanceKey::bound`), changed by `GovernanceCommand::SetSetting { key, value, by, reason }`,
journaled as `GovernanceFact::SettingSet { key, value, by, reason, at }`, in force from the next
step and replayed from the journal. The engine gives `governance_setting(key)` and
`set_governance_setting((key, value), (by, reason), today)`; `GovernanceKey::from_name` reads
the names below (for `smriti config get/set`).

| Name | Default | Range |
|---|---|---|
| `governance.holds_max` | 4,096 | 1–65,536 |
| `governance.approvers_max` | 16 | 1–16 |
| `governance.rules_max` | 64 | 1–64 |
| `governance.picture_copies_min` | 3 | 1–16 |
| `governance.picture_media_min` | 2 | 1–8 |
| `governance.picture_off_site_min` | 1 | 0–16 |
| `governance.allow_unreachable_override` | 0 | 0–1 |
| `governance.purge_wait_ms` | 2,592,000,000 (30 days) | 0–315,360,000,000 |

Extension points (traits, with a default shipped): `LabelLookup` (`NoLabels`), `PlaceMedia`
(`DeclaredMedia`), `RecordSource` (the engine's index).

## The holding area

An authorized removal does not delete at once. Its copies wait in a holding area until
`purge_not_before` (the authorization's moment plus `governance.purge_wait_ms`): still on disk,
out of every governance count (`ObjectGovernance::withheld`) and every view, never served. Views
read the hook `smriti_core::removal_view_state(record, place) -> ViewState` (`Kept`,
`HeldForPurge { until }`, `Purging`, `Removed`) and show a copy only while it is `Kept`. During
the wait a person cancels with `GovernanceCommand::CancelRemoval { object, by, reason }`
(journaled `RemovalCancelled`). `GovernanceCommand::PurgeDue` then begins the purge of every
removal whose wait ended, only if its proof holds again at that moment (journaled `PurgeStarted`),
and the core holds and checks guarantee 5's witnesses afresh at the removal itself. The
certificate is issued after the purge and names `authorized_at` and `purge_started_at`.

## The two removal flows

**End of retention: everywhere.** Needs the retention ended, no named hold, no protective rule,
`approvers_min` distinct approvers, and every copy reachable, or a person's decision to go on (the
unreachable copies are then left and listed). Copies at offline-only places are left and listed:
nothing is removed from them automatically (guarantee 5). The copies are removed **without
witnesses**: removing every copy cannot have two other copies standing. The proof is the recorded
decision. This is the one exception to guarantee 5's witnesses, and it can only be reached through
a journaled `RemovalAuthorized` fact with the cause `EndOfRetention`.

**Leaving a place.** Needs no hold, no protective rule, the approvers, the rule's moment come (when
a rule names the place), the copy there reachable, every other copy reachable (or a person's
decision), fresh verified copies on at least the rule's number of distinct other devices (never
fewer than guarantee 5's floor), the floor's copies at other sites, one copy at an offline-only
place, and every matching rule's target still met without the copy. The core then removes the copy
with the usual proof of guarantee 5 (held, freshly checked witnesses).

## Reasons an object is left out (closed)

`UnknownObject`, `UnknownPlace`, `Held`, `Protected`, `NoRetention`, `RetentionNotEnded`,
`AlreadyAuthorized`, `TooFewApprovers`, `CopyUnreachable`, `NoCopyThere`, `OfflineOnlyPlace`,
`LeaveNotYet`, `TooFewCopiesElsewhere`, `NoOfflineCopyElsewhere`, `BelowPolicy`, `NothingToRemove`.

Why a copy was left by an authorized removal (closed): `Unreachable`, `OfflineOnly`.

## Public signatures (for the CLI and the control API)

From `smriti-engine` (all errors typed):

```rust
impl Engine {
    pub fn set_label_lookup(&mut self, labels: Box<dyn LabelLookup>);
    pub fn governance(&self) -> &GovernanceBook;
    pub fn dry_run(&self, commands: &[GovernanceCommand], today: CalendarMs)
        -> Result<DryRunReport, GovernanceError>;
    pub fn govern(&mut self, commands: &[GovernanceCommand], today: CalendarMs)
        -> Result<GovernOutcome, GovernanceError>;
    pub fn due(&self, today: CalendarMs) -> Vec<DueEntry>;
    pub fn governance_setting(&self, key: GovernanceKey) -> u64;
    pub fn set_governance_setting(&mut self, (key, value): (GovernanceKey, u64), (by, reason): (PersonId, Reason), today: CalendarMs)
        -> Result<GovernOutcome, GovernanceError>;
    pub fn load_certificate_key(&self, path: &Path) -> Result<CertificateKey, GovernanceError>;
    pub fn issue_certificates(&mut self, key: &CertificateKey, today: CalendarMs)
        -> Result<Vec<SignedCertificate>, GovernanceError>;
    pub fn certificates(&self, object: ObjectId) -> Result<Vec<SignedCertificate>, GovernanceError>;
}
pub fn verify_certificate(certificate: &SignedCertificate, trusted: Option<&[u8; 32]>)
    -> Result<(), CertificateError>;
pub fn verify_certificate_bytes(bytes: &[u8], trusted: Option<&[u8; 32]>)
    -> Result<SignedCertificate, CertificateError>;
pub fn rebuild_governance(places: &[PlaceSpec], settings: &SettingsDraft)
    -> Result<GovernanceBook, EngineError>;
impl CertificateKey {
    pub fn from_seed(seed: [u8; 32]) -> CertificateKey;
    pub fn public_key(&self) -> [u8; 32];
    pub fn sign(&self, body: CertificateBody) -> SignedCertificate;
}
pub struct GovernOutcome { pub facts: u64, pub approvals: Vec<(ObjectId, PlaceId)>, pub left_out: Vec<LeftOut> }
pub enum GovernanceError { Plan(GovernError), Refused(Answer), Engine(EngineError), Index(DecodeError), KeyFile(KeyFileError) }
pub enum KeyFileError { Unreadable(io::Error), OnPlace(PathBuf), WrongForm }
pub enum CertificateError { Unreadable(DecodeError), BadKey, BadSignature, UntrustedKey }
```

From `smriti-core` (pure, no I/O):

```rust
pub enum GovernanceCommand {
    SetPolicy { policy: Policy, by: PersonId, reason: Reason },
    SetHold { name: HoldName, scope: HoldScope, by: PersonId, reason: Reason },
    ReleaseHold { name: HoldName, scope: HoldScope, by: PersonId, reason: Reason },
    SetRetention { object: ObjectId, until: CalendarMs, by: PersonId },
    SetUnreachableOverride { allowed: bool, by: PersonId, reason: Reason },
    SetSetting { key: GovernanceKey, value: u64, by: PersonId, reason: Reason },
    CancelRemoval { object: ObjectId, by: PersonId, reason: Reason },
    PurgeDue,
    ApplyRetentionPolicy,
    Remove(RemovalAsk),
}
pub struct RemovalAsk { pub object: ObjectId, pub cause: RemovalCause, pub approvers: Vec<PersonId>,
                        pub unreachable_override: Option<PersonOverride> }
pub enum RemovalCause { EndOfRetention, LeavePlace(PlaceId) }
pub enum HoldScope { Object(ObjectId), Selector(LabelSelector) }
pub struct Policy { pub rules: Vec<PlacementRule>, pub approvers_min: u8 }
pub struct PlacementRule { pub selector: LabelSelector, pub target: PlacementTarget, pub protective: bool }
pub struct PlacementTarget { pub copies: Vec<CopiesWanted>, pub offline_min: u8, pub off_site_min: u8,
                             pub retain_for: Option<DurationMs>, pub leave: Option<LeavePlace> }
pub struct CopiesWanted { pub level: DomainLevel, pub media: Option<MediaKind>, pub count: u8 }
pub struct LeavePlace { pub place: PlaceId, pub not_before: CalendarMs, pub copies_elsewhere: u8 }
pub struct LabelSelector { pub terms: Vec<LabelTerm> }
pub enum LabelTerm { Equals { key: String, value: String }, Exists { key: String } }
pub trait PlaceMedia { fn media(&self, place: PlaceId) -> MediaKind; fn offline(&self, place: PlaceId) -> bool; }
pub trait LabelLookup { fn labels(&self, object: ObjectId) -> Labels; }   // Labels = BTreeMap<String, String>
pub struct DryRunReport { pub facts: u64, pub objects_touched: u64, pub bytes_touched: ByteCount,
    pub copies_removed: u64, pub objects_removed_everywhere: u64, pub bytes_freed: ByteCount,
    pub left_out: Vec<LeftOut>, pub before: PolicyPicture, pub after: PolicyPicture }
pub struct PolicyPicture { pub objects: u64, pub bytes: ByteCount, pub meeting: u64,
    pub short_of_copies: u64, pub short_of_media: u64, pub short_of_off_site: u64 }
pub struct LeftOut { pub object: ObjectId, pub reason: LeftOutReason }
pub struct DueEntry { pub until: CalendarMs, pub object: ObjectId, pub held: bool, pub authorized: bool }
pub enum GovernError { Policy(PolicyProblem), Selector(SelectorProblem), UnknownObject(ObjectId),
    HoldExists(HoldName), HoldNotFound(HoldName), TooManyHolds, TooManyApprovers, OverrideNotAllowed, NothingToCancel(ObjectId), Setting(GovernanceSettingProblem) }
impl PersonId / HoldName / Reason { pub fn new(text: &str) -> Result<Self, TextProblem>; pub fn as_str(&self) -> &str; }
impl SignedCertificate { pub fn to_bytes(&self) -> Vec<u8>; pub fn from_bytes(bytes: &[u8]) -> Result<Self, DecodeError>; }
// Lower level: plan_governance, dry_run, due, authorize_removal, effective, finished_removal,
// GovernanceBook, Estate, RecordSource, Command::Govern(GovernanceFact).
```

A CLI verifying a certificate needs only `SignedCertificate` bytes and `verify_certificate_bytes`,
with the trusted public key passed by the person; no archive, no place, no network.

## How it sits in the code

- `smriti-core/src/model/governance/`: the types and their canonical encoding; the facts travel
  inside one new journal fact, `Fact::Governance`, under tag 23 (governance has 23..=29; sub-tags of its own inside).
- `smriti-core/src/ledger/governance/`: the book, the policy read for an object, the 3-2-1
  picture, authorization, the planner shared by the real run and the dry run, the due list and the
  certificate body.
- `smriti-core/src/archive/governing.rs`: the door: `Command::Govern` is checked against its limits
  and journaled; an object in the window learns it at once.
- `smriti-core/src/archive/removal.rs`: a named hold stops the core's removal; an authorized removal
  at the end of retention takes no witnesses.
- `smriti-engine/src/governance/`: planning against the index, journaling, the hold check at the
  removal wish, signing and verifying, the key file check, the rebuild of the book.

## Limits and what is not built

- The holding area takes copies out of governance's counts and views; the core's own copy
  count (repair) still counts them while they are on disk, so repair does not write new copies of
  an object about to be purged.
- The core's repair planner still works to its one copies target (`copies_target` at
  `count_level`). The policy's targets are read per object for the 3-2-1 picture and as a floor of
  leaving (`BelowPolicy`); a policy-driven repair is later work.
- Holds by selector are checked by the engine (it has the labels); holds on one object also by the
  core. A selector hold set while a removal wish is already at a place cannot call it back.
- Copies at offline-only places are never removed by the engine; a certificate lists them as left.
