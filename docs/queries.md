# Status, labels and queries

What the engine answers about the archive, for the command line (`smriti status`, `smriti
query`) and the control API to bind to. Everything here reads the index, which is folded from
the journal, so the files alone give the same answers (guarantee 6). Copies are counted as
guarantee 4 counts them: only copies verified within their place's maximum age, once per
distinct domain node at the settings' counting level, a group of disks being one device.

## Declared attributes

| Call | Meaning |
|---|---|
| `PlaceSpec::with_media(media: MediaKind, offline: bool) -> PlaceSpec` | A place's medium and offline mark, declared at every opening when the journal differs |
| `Engine::describe_place(PlaceAttributes) -> Result<Answer, EngineError>` | Declare or change them later; the same again is `AlreadyHad` |
| `Engine::group_devices(DeviceGroup) -> Result<Answer, EngineError>` | Several disks, each declared as a device, form one device |

`MediaKind`: `Unknown` (never a kind of its own), `SpinningDisk`, `SolidState`, `Tape`,
`OpticalDisc`, `ObjectStore`, `RemovableDisk`. `Arrangement`: `Striped`, `Mirrored`, `Parity`,
`Spanned`. A disk joins one group once, at its device's site; a group's device is no disk.

## The 3-2-1 picture (`smriti status`)

| Call | Meaning |
|---|---|
| `Engine::three_two_one() -> Result<ThreeTwoOneTotals, EngineError>` | Objects and bytes in all; objects with 3 copies, 2 kinds of medium, 1 copy offline or off-site, all three, and the bytes of those |
| `Engine::spread(ObjectId) -> Result<Option<Spread>, EngineError>` | One object: `copies`, `media_kinds`, `offline`, `sites`; `Spread::rule()` gives the three parts |
| `Index::for_each_spread((DomainLevel, TimeMs), &mut dyn FnMut(ObjectId, Spread) -> ControlFlow<()>)` | Every object's spread, in id order |

A node gives one kind of medium (the lowest declared among its places), so the kinds never
outnumber the copies. Off-site means fresh copies at two sites or more.

## Labels

Opaque `key = value` strings per object; Smriti never reads meaning into them. Keys are 1 to 64
bytes of `a-z0-9._-` starting with a letter or a digit; values 1 to 256 bytes without control
characters; at most 32 labels per object.

| Call | Meaning |
|---|---|
| `Engine::offer_labelled(Offer, Vec<Label>) -> Result<Answer, EngineError>` | Offer an object and set its labels |
| `Engine::relabel(LabelChange) -> Result<Answer, EngineError>` | Set and unset keys later, journaled; a change past the limits is `EngineError::Labels(LabelProblem)` |
| `Engine::labels(ObjectId) -> Vec<Label>` | The labels now, sorted by key, read from the paged index (owned, since they may lie in a page on disk) |
| `label_history(&[PlaceSpec], &SettingsDraft, ObjectId, &mut dyn FnMut(RecordNo, &LabelChange) -> ControlFlow<()>) -> Result<(), EngineError>` | Every change, in journal order, from the places' files |

## Queries (`smriti status --by label=KEY`, `smriti query ...`)

Each query reads one record at a time and gives rows to a visitor, which may return
`ControlFlow::Break(())` to stop. Grouping queries keep at most `GROUPS_MAX_DEFAULT` (4,096)
groups and fail with `QueryError::TooManyGroups` beyond; the `Index` methods take the bound as an
argument. Rows come in a fixed order. Errors are `QueryError::{Index, TooManyGroups, Key,
UnknownNode}`. The engine methods judge with `Engine::query_rule()`: the settings' counting
level and copies target and the engine's moment.

| CLI | Call | Rows |
|---|---|---|
| `smriti status --by label=KEY` | `Engine::status_by_label(&str, &mut dyn FnMut(&LabelRow) -> ControlFlow<()>) -> Result<(), QueryError>` | `LabelRow { value: Option<String>, protection, objects, bytes }`, by value (no value first), then protection |
| `smriti query lost-if <domain>` | `Engine::lost_if(DomainId, &mut dyn FnMut(&LossRow) -> ControlFlow<()>)` | `LossRow { object, bytes, valid_now, valid_after }`, objects left with no valid copy, in id order |
| `smriti query below-target [--label KEY=VALUE]` | `Engine::below_target(Option<&Label>, &mut dyn FnMut(&BelowRow) -> ControlFlow<()>)` | `BelowRow { object, bytes, valid, protection }`, in id order |
| `smriti query oldest-check --by label=KEY` | `Engine::oldest_check_by_label(&str, &mut dyn FnMut(&OldestRow) -> ControlFlow<()>)` | `OldestRow { value, object, place, at }`, one per value |

`Index::lost_if(node, (QueryRule, below), visit)` takes any bound: the objects that would keep
fewer than `below` valid copies. A node can be a site, a device, a volume, or a disk of a group,
which stands for its whole device (the safe side for a striped set).

`Protection` (ordered): `Protected` (at least the target), `BelowTarget` (two valid copies or
more), `AtRisk` (one or none, with a copy last seen intact), `Lost` (no copy last seen intact).
`protection(&ObjectRecord, &PlaceTable, QueryRule) -> Protection` judges one record.
