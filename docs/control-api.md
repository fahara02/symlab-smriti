# Smriti control API, version 1

The wire contract between the Smriti daemon and the program that drives it (the host). It is
the only thing a host binds to: names, shapes, codes and numbers here do not change within
`/v1`. Additions inside `/v1` are only new fields, new event kinds, new error codes in
`details`, and endpoints that move from "reserved" to "built"; a host must ignore what it does
not know. Anything that would break a host goes to `/v2`, served beside `/v1` for at least one
release.

Status of this text: **stable for the parts marked built (B)**; parts marked reserved (R) have
their path, request and result fixed now and answer the error `not_built` until they are built.
A host can call `GET /v1/status` and read `features` to learn which are built in the daemon it
talks to.

## 1 Transport

| Item | Rule |
|---|---|
| Protocol | HTTP/1.1, request and response bodies JSON (`Content-Type: application/json`, UTF-8). |
| Linux | A unix socket, by default `<home>/api.sock`, made with mode `0600`. The host connects with any HTTP client that can dial a unix socket; the `Host` header may be anything. |
| Windows and others | Loopback TCP only (`127.0.0.1`, never another address). The port is chosen by the operator or by the system; the daemon writes the address it listens on, as `127.0.0.1:<port>` and a newline, to `<home>/api.address` once it is ready. |
| Token | The operator creates a file holding the token (at least 32 bytes of printable ASCII, no spaces; a trailing newline is ignored), by default `<home>/api.token`. On unix the daemon refuses to start if the file can be read by group or others. The token is never taken from a command line or an environment variable, and the daemon never writes it to a log or an answer. Every request carries `Authorization: Bearer <token>`; the daemon compares in constant time. A missing or wrong token gets `401 unauthorized`, with no detail of which. |
| Connections | The daemon may close the connection after each response (`Connection: close`). A host must not rely on keep-alive. |
| Sizes | A request body is at most 1 MiB (`413 body_too_large`). A request line and headers are at most 16 KiB. |
| Later | gRPC (R): one service `smriti.v1.Control` with one method per command below, the same field names (the JSON names here are the proto field names), the same error codes in `google.rpc.Status.details`. The event stream becomes a server stream with the same cursor. Nothing in this text depends on HTTP beyond the status-code mapping in section 4. |

## 2 Common shapes

- **Object id**: 64 lowercase hex characters, the SHA-256 of the whole file.
- **Place id**: a UUID in its canonical lowercase form, `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
- **Times**: `*_ms` fields are milliseconds since 1970-01-01 UTC, as JSON integers.
- **Numbers**: all counters and sequence numbers are JSON integers, unsigned, below 2^53.
- **Paths**: absolute, in the daemon machine's own form. An offered file must lie under one of
  the daemon's configured offer roots, a fetch destination under one of its fetch roots
  (`403 path_not_allowed` otherwise). Paths with `..` components are refused (`400 path_invalid`).
- **Labels**: an object of string keys to string values, opaque to Smriti; keys 1 to 64 bytes
  of `a-z0-9._-` starting with a letter or a digit, values 1 to 256 bytes without control
  characters, at most 32 labels per object (the engine's `Label` rules).
- **Protection** of an object, ordered: `protected` (valid copies at least the target),
  `below_target` (two valid copies or more), `at_risk` (one or none, with a copy last seen
  intact), `lost` (no copy last seen intact). The engine's `Protection`.
- **Person**: a string of 1 to 128 bytes naming who acts, as the host knows them (an account
  id). The daemon records it; it does not check it.
- **Lists** are always in a stated, deterministic order (given per endpoint). A paged list
  answers `next`, an opaque cursor string (or null at the end); the host passes it back as
  `after` unchanged and never builds or reads one. A cursor stays valid across restarts of the
  daemon.
- **Every command** takes an optional `person` besides its own fields (required where the
  table says so). It is written into every event the command causes, with the command's
  idempotency key, so an audit trail is a plain read of the event stream.

### Commands

`POST /v1/query` and `POST /v1/conflicts/preview` are reads: they need no idempotency key and
change nothing. Every other `POST` is a command.

Every command is a `POST` (or `PATCH /v1/config`) with a JSON body (`{}` when it has no fields) and a header
`Idempotency-Key: <key>`, where `<key>` is 1 to 128 characters of `[A-Za-z0-9._:-]`.

- The first request with a key is carried out; its answer (status code and body) is kept.
- A later request with the same key and the same body gets the kept answer again, with the
  header `Idempotent-Replay: true`, and is not carried out again.
- A later request with the same key and a different body gets `422 idempotency_key_reused`.
- A missing key gets `400 idempotency_key_missing`.
- Kept answers survive a restart of the daemon. At least the last 65,536 keys are kept; an older
  key is forgotten and is carried out again as new. Every command is safe to carry out twice
  (the archive itself is idempotent), so a forgotten key costs time, never data.
- A request that waited more than 30 seconds for the daemon without starting gets
  `503 busy` and was **not** carried out; it may be sent again with the same key.

A command's success is `200` with its result object. Every result carries `at_seq`: the number
of the last event written when the command finished, so a host can read the events that the
command caused with `GET /v1/events?after=<earlier at_seq>`.

### Errors

Every error is a non-2xx status with this body:

```json
{
  "error": {
    "code": "cursor_too_old",
    "message": "events before 1001 are no longer kept",
    "next": "read GET /v1/status, then follow GET /v1/events?after=<last_seq>",
    "retryable": false,
    "details": { "oldest_seq": 1001, "last_seq": 5210 }
  }
}
```

`code` is one of the closed set in section 4. `message` is for people and may change. `next`
says what to do. `retryable` is true when the same request, sent again later with the same
idempotency key, may succeed. `details` is an object whose fields depend on the code.

## 3 Endpoints

B = built in 1.0.0. R = reserved: answers `501 not_built` in 1.0.0.

### 3.1 Status and query

| | Method and path | Request | Result |
|---|---|---|---|
| B | `GET /v1/status` | | `api_version` (`"1"`), `daemon_version`, `stream` (the event stream's id, a UUID), `last_seq`, `oldest_seq`, `state` (`running` \| `paused`), `epoch` (this run's number), `places` (sorted by place id: `place`, `attached`), `counts` (`objects`, `offered`, `accepted`, `already_accepted`, `not_accepted`, `receipts`, `committed`, `replayed`, `failures`), `protection` (below), `jobs` (`queued`, `running`), `features` (each feature name below to `true`/`false`) |
| B | `POST /v1/query` | `objects`: list of object ids (at most 1,000) | `records`: one per id asked, in the order asked: `object`, `found` (bool), and when found `size`, `derived_from` (id or null), `withdrawn`, `held`, `valid_copies` (the count the archive uses), `target` (copies wanted), `copies` (sorted by place id: `place`, `state` (`verified` \| `damaged` \| `missing` \| `set_aside` \| `removed`), `checked_ms` (the moment of the read the state comes from, or null), `counts` (bool, below)), `holds` (count of open holds), `approvals` (sorted place ids) |
| B | `GET /v1/objects?state=<s>&after=<cursor>&limit=<n>` | `state` optional: `all` (default), `below_target`, `damaged` (at least one damaged or missing copy), `held`, `oldest_check`; `limit` 1..1000 (default 100) | `objects`: object ids; `next`. Order: ascending object id, except `oldest_check`: by the oldest `checked_ms` among the object's live copies, oldest first (never checked first), then object id |
| B | `GET /v1/objects?label=<key>:<value>` | combined with `state` and the cursor; the value percent-encoded | the objects that carry that label, paged as above. Feature `objects_by_label` (labels in `POST /v1/query` are still `query_labels`) |
| R | `POST /v1/query` with `labels` or `where` | `labels`: labels every object must carry; `where`: reserved expression | as above; feature `query_labels` |
| R | `POST /v1/query/at_risk` | `domain` (a site, device, volume, or disk of a group: a node number), `after`, `limit` | `objects` (count), `bytes`, `rows` (paged, ascending object id: `{object, bytes, valid_now, valid_after}`), `next`: the objects left with no valid copy if that node failed. Feature `at_risk` (the engine's `lost_if`, `LossRow`); an unknown node is `404 unknown_domain` |
| R | `GET /v1/status/by_label?key=<key>` | | `rows`: `{value, protection, objects, bytes}`, by value (no value, as null, first) then protection. Feature `labels` (the engine's `status_by_label`, `LabelRow`); more than 4,096 groups is `409 too_many_groups` |
| R | `POST /v1/query/below_target` | optional `label` (`{key, value}`), `after`, `limit` | `rows` (ascending object id: `{object, bytes, valid, protection}`), `next`. Feature `labels` (the engine's `below_target`, `BelowRow`) |
| R | `GET /v1/query/oldest_check?key=<key>` | | `rows`: `{value, object, place, at_ms}`, one per value. Feature `labels` (the engine's `oldest_check_by_label`, `OldestRow`) |
| R | `POST /v1/labels/set` | `object`, `set` (labels), `unset` (keys), `person`, `reason` | `object`, `labels` (now, sorted by key). Feature `labels` (the engine's `relabel`); a change past the limits is `400 bad_request` with `details.field` |

**`counts` of a copy** is the archive's own rule (guarantee 4), so a host never derives it: the
copy is verified, its check is younger than its place's `check_age_days`, its place is declared
in the tree of what fails together, and it is the first such copy (lowest place id) on its node
at the counting level (`device` by default). Two copies on one device: one counts.
`valid_copies` is the number of copies whose `counts` is true.

**`protection` in status**: `target` (the archive's copies target), and, each an object
`{objects, bytes}`: `meeting_target` (valid copies >= target), `below_target`, `offline_copy`
(at least one counted copy at an offline place); and `three_two_one`, the engine's
`ThreeTwoOneTotals`: `objects`, `bytes`, `three_copies` (objects with at least three valid
copies), `two_media` (on at least two kinds of medium), `one_away` (a copy offline or at
another site), `all_three`, `all_three_bytes`. `three_two_one` is null until feature `media`.

With feature `labels`, a query record also carries `labels` (sorted by key) and `protection`;
until then both are absent.

### 3.2 Taking objects in

| | Method and path | Request | Result |
|---|---|---|---|
| B | `POST /v1/offer` | `path`, optional `sha256` (the host's own hash, checked: `422 digest_mismatch`), `labels`, optional `origin` (string), `names` (list of strings), `derived_from` (object id) | `object`, `outcome` (`accepted` \| `already_accepted` \| `not_accepted`), `copies` (as in query), `labels_kept` (bool) |
| B | `POST /v1/offer/upload` | the object's bytes as the body (at most 64 MiB); headers `Smriti-Sha256` (optional, checked: `422 digest_mismatch`), `Smriti-Labels` (a JSON object), `Smriti-Origin`, `Smriti-Names` (a JSON list) | as `POST /v1/offer`. The bytes are written to `<home>/intake` under their SHA-256 (synced, then renamed) and offered from there; the waiting copy goes once answered. For a host whose files the daemon cannot read, such as sound forwarded by a speech hub: answer the hub only after `outcome` is `accepted` or `already_accepted`. |
| B | `POST /v1/adopt` | `root`, `labels`, `manifest_suffix` (e.g. `.manifest.json`), optional `foreign_digest_method` | a job (section 3.5) of kind `adopt`; its items are the files found |

A `200` answer to an offer is not by itself a receipt: the receipt is `outcome` `accepted` (or `already_accepted`). A full archive answers `200` with `outcome` `not_accepted`, and the object is then kept nowhere.

The daemon reads and hashes the offered file itself; it never writes or moves it. The answer
comes once the archive has decided: `accepted` means the object's first copy is durable and
journaled. In 1.0.0 labels are checked and recorded in the event `object.offered`, and
`labels_kept` is `false`; once feature `labels` is built they are kept with the object and
`labels_kept` is `true`.

### 3.3 Places and volumes

| | Method and path | Request | Result |
|---|---|---|---|
| B | `GET /v1/places` | | `places`, sorted by place id: `place`, `attached`, `removable`, `checked_out` (removable volumes; null for others), `site`, `device`, `device_group` (null until feature `media`), `volume` (node numbers), `media_kind` (null until feature `media`; then `unknown`, `spinning_disk`, `solid_state`, `tape`, `optical_disc`, `object_store`, `removable_disk`), `offline` (removal from it is never automatic), `check_age_days`, `last_full_check_ms` (or null), `can_hold`, `read_only`, `used_bytes`, `free_bytes`, `total_bytes` (null until feature `telemetry`) |
| B | `POST /v1/places/attach` | `place` | `place`, `attached: true` |
| B | `POST /v1/places/detach` | `place` | `place`, `attached: false`. Its copies are away, never missing. |
| B | `POST /v1/places/describe` | `place`, `media_kind`, `offline` (bool) | `place`, `changed` (false when the same as before). Feature `media` (the engine's `describe_place`) |
| B | `POST /v1/devices/group` | `group` (a node number), `disks` (device node numbers), `arrangement` (`striped` \| `mirrored` \| `parity` \| `spanned`) | `group`, `changed`. Feature `media` (the engine's `group_devices`); a group counts as one device |
| B | `POST /v1/volumes/attach` | `path` (a mount point) | `place`, `recognized` (bool: the volume carries a place id this archive knows), `attached`. Feature `volumes` |
| B | `POST /v1/volumes/detach` | `place` | `place`, `attached: false`, `safe_to_unplug` (bool) |
| B | `POST /v1/volumes/label` | `path` (a mount point), `place` (a declared removable place), `person`, `reason` | `place`, `labelled: true`, `attached`. A blank disk is written only after this. Feature `volumes` |
| B | `POST /v1/volumes/location` | `place`, `value` (where it is), `person`, `reason` | the volume's custody, as `GET /v1/volumes/custody`. Feature `volumes` |
| B | `POST /v1/volumes/custodian` | `place`, `value` (who keeps it), `person`, `reason` | as above |
| B | `POST /v1/volumes/checkout` | `place`, `taken_by`, `to`, `person`, `reason` | as above, `checked_in: false` |
| B | `POST /v1/volumes/checkin` | `place`, `returned_by`, `location`, `condition`, `person`, `reason` | as above, `checked_in: true` |
| B | `GET /v1/volumes/custody?place=<id>` | | `place`, `attached` (plugged in now), `checked_in` (not taken out), `location`, `custodian`, `checked_out` (`taken_by`, `to`, `reason`, `at_ms`, `recorded_by`, or null), `condition`, `history` (each `number`, `at_ms`, `person`, `reason`, `change` with its `kind`: `location` \| `custodian` \| `check_out` \| `check_in`). Attached and checked in are told apart: a removal is never prepared for a copy on a disk that is not attached. |
| R | `POST /v1/places/add` | `kind` (`folder` \| `s3` \| `http`), `settings`, `domain` | `place`. Features `places_s3`, `places_http` |

A place the daemon was not opened with gets `404 unknown_place`.

### 3.4 People's decisions

| | Method and path | Request | Result |
|---|---|---|---|
| B | `POST /v1/holds/set` | `object`, `person` (required), `reason` (1..1,024 bytes), `kind` (a free string, 1..64 bytes, e.g. `legal`, `review`), optional `until_ms` | the hold: `hold` (an integer, never reused), `object`, `kind`, `reason`, `person`, `set_ms`, `until_ms` or null |
| B | `POST /v1/holds/release` | `hold`, `person` (required), `reason` | the hold, with `released_ms`. The object stays held while any other hold on it is open. |
| B | `GET /v1/holds?object=<id>&after=<cursor>&limit=<n>` | `object` optional | `holds` (open ones, ascending `hold`), `next` |
| B | `POST /v1/removals/approve` | `object`, `place`, `approvers` (list of persons, at least one), `reason` | `object`, `place`, `approved: true`. The removal runs only with proof (two other checked copies on different devices, one at another site, held); approval alone removes nothing. |
| R | `POST /v1/removals/approve` with `approvers_required` > 1 | | use `POST /v1/removals/request` (3.8); feature `approvals_n` |
| B | `POST /v1/corrections` | `retired`, `by` (object ids), `person`, `reason` | `retired`, `by`, `person`, `reason`: `by` supersedes `retired`, which is hidden from views and kept; undone by the reverse correction. A changed origin is `Link`, hiding is `Withdraw` (people's decisions). Feature `corrections` |
| R | `GET /v1/head` | | the journal head anchor: `number`, `hash`, `signed`. Feature `head_anchor` |

Holds map to the engine's named holds with feature `holds_named` (3.8). A hold is kept until
released. In 1.0.0 `until_ms` is recorded and shown, and a hold whose
`until_ms` has passed is still open until released; automatic release is feature `retention`.

In 1.0.0 the person, approvers and reason are recorded in the event stream and the daemon's
kept answers; the archive's journal records the decision itself. They move into the journal
with feature `decision_audit` (R).

### 3.5 Jobs: fetch back, adopt, cancel

A job is long work done in the background, in the order queued.

| | Method and path | Request | Result |
|---|---|---|---|
| B | `POST /v1/fetch` | `items`: list (1..10,000) of `{object, destination}` | the job, `state: queued` |
| B | `GET /v1/jobs/{job}` | | the job |
| B | `GET /v1/jobs?after=<job>&limit=<n>` | | `jobs` in ascending job number; `next` |
| B | `POST /v1/jobs/cancel` | `job` | the job, `state: cancelled` (or its final state if it had ended: then `409 job_finished`) |
| R | `POST /v1/jobs/settings` | `job`, `priority`, `window` (daily start and end), `bandwidth_bytes_per_s` | features `job_priorities`, `job_windows`, `bandwidth_cap` |

A job: `job` (an integer, ascending, never reused), `kind`, `state`, `priority` (`person` \|
`new` \| `repair` \| `check` \| `sync`; in 1.0.0 fixed by kind: fetch is `person`, adopt is
`new`), `created_ms`, `started_ms` and `finished_ms` (or null), `resumed_after_restart` (bool:
the daemon restarted while the job was queued or running, and took it up again), `progress`
(`done` and `total` items, `bytes_done`, `bytes_total` (or null while unknown, as during an
adopt's walk), `rate_bps` (bytes per second measured over the job's running time so far, or
null before any byte), `eta_ms` (or null when unknown)), `counts` (`sent`, `refused`,
`failed`), and `items` (in the order given; for adopt, in the walk's order, at most
the last 10,000 kept): `object`, `destination` (fetch) or `path` (adopt), `result` (`pending`
\| `sent` \| `refused` \| `failed` for fetch; `accepted` \| `already_accepted` \|
`not_accepted` \| `held_back` \| `failed` for adopt), `reason` (a code from the table below, or
null), `attempts`.

Job kinds, a closed set: `fetch` (B), `adopt` (B), `copy` (to a place or volume), `check`
(read back a set), `repair`, `view_build`, `drill`, `import`, `removal`, `sync` (all R; a
request that would make one answers `not_built`).

For an adopt, `counts.sent` counts files accepted or already accepted, `counts.refused` files
held back (their manifest states another hash than the file has), `counts.failed` files not
accepted.

Job states: `queued` → `running` → one of `done` (every item sent or accepted), `partly_failed`
(at least one item refused or failed, at least one done), `failed` (no item done),
`cancelled`. A job waits in `queued` while the daemon is paused.

A fetch that could not read a copy, or found it not hashing to its name, asks the archive to check that one copy (`Command::CheckCopy`), once per copy and only after the job's files are delivered and the job is final. The job then gains `checks` (`{object, place, asked, refused}`) and the event `job.checks_asked` follows `job.finished`: a host that reads `checks` waits for that event, since `checks` appears after the job is final.

Fetch back writes each object to its destination as a new file (never over an existing one),
hashing every byte on the way; a file whose hash is not the object id is removed and the item
fails. Item reasons:

| Item reason | Result | Meaning |
|---|---|---|
| `unknown_object` | refused | The archive has no such object. |
| `withdrawn` | refused | A person withdrew it. |
| `destination_exists` | refused | Something lies at the destination already. |
| `path_not_allowed` | refused | The destination is outside the fetch roots. |
| `no_reachable_copy` | failed | No verified copy at an attached place. |
| `digest_mismatch` | failed | The bytes read did not hash to the object id. |
| `io` | failed | Reading or writing failed. |

**Cancel keeps what is finished**: cancelling stops a job between two items. Every item
already finished stays as it is (a fetched file stays at its destination, an accepted object
stays accepted); the item in hand is either finished or left with nothing written (a partial
destination file is removed). Nothing is half-done. A job that was queued or running when the
daemon stopped is taken up again at its start: items already finished are found as such (a
destination holding the object's exact bytes counts as `sent`; an object already accepted as
`already_accepted`), and the job carries `resumed_after_restart: true`.

A refused item is final at once. A failed item is tried again at most twice more (three
attempts in all), then is final. A job never retries forever: once every item is final the job
is final, and a final job never runs again. To try again, queue a new job.

### 3.6 Control

| | Method and path | Request | Result |
|---|---|---|---|
| B | `POST /v1/pause` | `person`, `reason` | `state: paused`. The daemon finishes the wish in hand, then starts no more background work: no new jobs, no routine checks or repairs. Status, query and events still answer. Commands that change the archive (offer, attach, detach, holds, approvals) get `409 paused`. |
| B | `POST /v1/resume` | `person`, `reason` | `state: running` |
| B | `POST /v1/read_only` | `on` (bool), `person`, `reason` | `read_only`. A standing mode, unlike a pause: reads are served, every change is refused with `409 read_only`, and the daemon does no work of its own, so nothing on any place changes. `[api] read_only = true` starts the daemon in it; `GET /v1/status` says `state: read_only` |
| B | `POST /v1/readback` | `place`, `person` | `place`, `checked_ms`, `copies`, `counts` (`ok`, `missing`, `damaged`, `unreadable`), `not_ok` (`{object, result}`). Verify-only: every copy the index lists at the place is read and hashed; nothing is repaired and nothing is written to any place, so it is allowed in read-only mode. The results are kept in the daemon's own folder, not in the journal (which lives on the places) |
| B | `GET /v1/readback?place=<id>` | | `place`, `copies`: the last read-back of each copy, `{object, checked_ms, result}` |
| R | `POST /v1/drill` | `seed`, `sample` (count), `destination_place` | a job of kind `drill`. Feature `drill` |
| R | `POST /v1/views` | `name`, `root`, `select` | a view built by reflink. Feature `views` |
| R | `POST /v1/share-lock` | `place`, `person`, `reason` | feature `share_lock` |
| R | `POST /v1/places/encryption` | `place`, `key_ref` | feature `encryption` |
| R | `GET /v1/health` | | the health gate: `ok` and reasons. Feature `health_gate` |
| R | `GET /v1/telemetry` | | counters and timings, text. Feature `telemetry` |

### 3.7 Conflicts (B, feature `conflicts`)

When the journals of the places disagree, the archive stops for a person (guarantee 7). The
daemon lists the disagreements, previews a choice, and carries it out. The kinds, choices and
rules are the engine's own (`ConflictKind`, `Choice` in `smriti-engine`, explained in
[conflicts.md](conflicts.md)); the strings here are their stable wire forms.

**Not a conflict**: an older disk's shorter journal (a prefix: the newest wins and the daemon
brings it up to date), and a record present at some places and not others.

| | Method and path | Request | Result |
|---|---|---|---|
| B | `GET /v1/conflicts` | | `conflicts`: every open or deferred conflict, sorted by (`number`, `writer`) |
| B | `POST /v1/conflicts/preview` | `conflict`, `choice` | the preview (below); writes nothing; no idempotency key needed |
| B | `POST /v1/conflicts/resolve` | `conflict`, `choice`, `person` (required: who decides), `reason` (required: why, in their words) | the resolution (below) |

**A conflict**:

| Field | Meaning |
|---|---|
| `id` | `"c"` and 12 hex digits of a hash of the record's number, its writer and its readings: the same journals always give the same ids |
| `kind` | one of the kinds below |
| `words` | the kind in plain words |
| `blocks_opening` | true when the archive cannot open until it is decided or deferred |
| `choices` | the allowed choice kinds, recommended first |
| `recommended` | the recommended choice, with its `place` or `path` when it names one |
| `number`, `writer` | the disputed record: its number and its writer (a place id) |
| `before`, `after` | the numbers of the writer's records before and after it, or null |
| `held` | how many of the writer's later records wait behind it |
| `readings` | each place's reading, sorted by place: `place`, `sha256`, `size`, `sound` (its seal matches), `written_at` (ms, or null when unreadable), `previous` (the number it links to, or null), `facts`: `{kind, object, name, place, words}` (object id, the object's name from its manifest, a place id, each or null; `words` in plain words) |
| `decision` | null while open; else the latest decision: `seq`, `choice`, `place`, `person`, `reason`, `at_ms`, `new_writer` |

**A choice**: `{ "kind": "<choice kind>" }`, with `"place": "<place id>"` for `keep_reading`
and `"path": "<folder of a place>"` for `restore_from_place` (that folder is only read; it
lies under the offer roots).

| Choice kind | What it does |
|---|---|
| `keep_reading` | that place's sound reading becomes the record at every place; the other readings are set aside, kept |
| `keep_both` | the earliest reading is kept, and the corrections the others add are given to the archive again, once, in the order written; refused if a reading adds anything but corrections |
| `resume_as_new_writer` | the record and its writer's later records are set aside, kept; the daemon writes under a new writer |
| `defer` | nothing changes on disk; the record and its writer's later records stay out until decided; the daemon writes under a new writer meanwhile |
| `restore_from_place` | a sound reading is copied from the folder at `path` (an old disk, a copy) and written at every place |

**The kinds** (a closed set):

| `kind` | When | `blocks_opening` | Choices, recommended first |
|---|---|---|---|
| `corrections_differ` | sound readings differ only by corrections that can all stand | yes | keep_both, keep_reading, resume_as_new_writer, defer |
| `correction_against_correction` | two corrections of the same object's origin disagree | yes | keep_both, keep_reading, resume_as_new_writer, defer |
| `withdrawal_against_link` | one reading withdraws an object another links | yes | keep_both, keep_reading, resume_as_new_writer, defer |
| `removal_against_other` | one reading records a removal (or its witness) the other does not | yes | keep_reading, resume_as_new_writer, defer |
| `observations_differ` | sound readings differ in what was stored or checked | yes | keep_reading, resume_as_new_writer, defer |
| `chain_break` | the places agree on a record that does not follow its writer's previous one; this covers two engines writing under one writer id in one run | yes | resume_as_new_writer, defer |
| `gap` | a record is missing at every place and later ones depend on it | yes | resume_as_new_writer, restore_from_place, defer |
| `damaged_everywhere` | every reading of a record is damaged and later ones depend on it | yes | resume_as_new_writer, restore_from_place, defer |
| `damaged_tail` | every reading of the writer's last record is damaged; nothing depends on it (its facts are lost unless restored) | no | resume_as_new_writer, restore_from_place, defer |
| `damaged_reading` | one place's reading is damaged; the others are sound and agree | no | keep_reading, defer |

**A preview**, and the `preview` field of a resolution: `conflict`, `choice`, `written` and
`set_aside` (record files, each `{place, number, writer}`), `left_out` (records left out of the
merge), `replayed` (facts given again, as in `readings.facts`), `objects_affected` (object ids
whose history changes), `new_writer` (or null), `chain_follows` (whether the writer's next
record follows the kept reading; null when it does not apply).

**A resolution**: `conflict`, `decision` (as in the conflict), `preview`, `already` (true when
the same choice had been carried out before: nothing was done again).

Errors of resolve and preview: `no_such_conflict` (404; `details.open` lists the open ids),
`conflict_choice_not_allowed` (409; `details.allowed`), `not_only_corrections` (409: keep_both
with a reading that adds other facts), `no_sound_reading` (409: the chosen place has no sound
reading; `details.sound_at`), `restore_source_unfit` (409: the folder has no sound reading of
the record, or is not a place), `already_resolved` (409: resolved before with another choice).

A merge that stops keeps the daemon from opening the archive: `GET /v1/status` answers
`state: "stopped"`, and every command that needs the archive answers `409 stopped_for_person`
with `details.stop` (`kind`, `number`, `writer`). Conflicts can be listed, previewed and
resolved all the same; a resolution that changed something makes the daemon open the archive
again at once (status then `running`, or `stopped` at the next conflict). The decision is
recorded at every place with its person, reason and the daemon's clock (`at_ms`), and the
event `conflict.resolved` is written. Conflicts that do not block opening (`damaged_tail`,
`damaged_reading`) are listed and resolved while the archive runs.

### 3.8 Governance: policy, named holds, retention, removals, certificates (R)

Placement policy, named holds, retention and the two removal flows are journaled facts of the
engine's governance (its `GovernanceCommand`, explained in `docs/governance.md`); nothing here
weakens guarantee 5. Every command below takes `dry_run` (bool, default false): with it the
daemon answers the engine's dry run for that command and writes nothing (no idempotency key is
needed then). `today_ms` is the daemon's calendar clock (ms since 1970 UTC) unless a dry run
passes its own.

| | Method and path | Request | Result (not `dry_run`) | Feature |
|---|---|---|---|---|
| B | `POST /v1/policy` | `policy`, `person`, `reason`, `dry_run` | an outcome. In 1.0.0 the policy's `approvers_min` only: a policy with `rules` answers `not_built` (feature `policy_rules`) | `policy` |
| B | `GET /v1/policy` | | `policy`: `approvers_min` and `rules` (their count), and `allow_unreachable_override` | `policy` |
| B | `POST /v1/policy/unreachable_override` | `allowed` (bool), `person`, `reason` | an outcome | `policy` |
| B | `POST /v1/policy/setting` | `key` (`holds_max`, `approvers_max`, `rules_max`, `picture_copies_min`, `picture_media_min`, `picture_off_site_min`, `purge_wait_ms`), `value`, `person`, `reason` | an outcome; a value out of its limits is refused with the engine's reason | `policy` |
| B | `POST /v1/removals/cancel` | `object`, `person`, `reason` | an outcome: the authorized removal waiting in the holding area is cancelled | `approvals_n` |
| B | `POST /v1/removals/purge_due` | | an outcome: removals whose wait in the holding area has ended are purged, their proof checked again now | `approvals_n` |
| B | `POST /v1/retention/set` | `object`, `until_ms`, `person`, `dry_run` | an outcome | `retention` |
| R | `POST /v1/retention/apply` | `person`, `dry_run` (sets each object's retention end from the first matching rule) | an outcome | `retention` |
| B | `POST /v1/removals/request` | `object`, `cause` (`{ "kind": "end_of_retention" }` or `{ "kind": "leave_place", "place": <id> }`), `approvers` (persons, distinct, at least the policy's `approvers_min`), optional `unreachable_override` (`{person, reason}`: go on although some copies are unreachable; they are left and listed; allowed only while `features.allow_unreachable_override` is true, else `409 override_not_allowed`), `dry_run` | an outcome | `approvals_n` |
| B | `GET /v1/due?today_ms=` | | `rows`: `{until_ms, object, held, authorized}`, by `until_ms` then object (paging with `after` and `limit` comes later) | `due_list` |
| B | `POST /v1/certificates/issue` | `person` | `certificates`: those issued for removals finished since the last issue | `removal_certificates` |
| B | `GET /v1/certificates?object=<id>` | | `certificates` of the object, oldest first | `removal_certificates` |
| B | `POST /v1/certificates/verify` | `certificate` (hex of its bytes), optional `trusted_key` (64 hex) | `valid: true` and the certificate, or an error below; needs no archive | `removal_certificates` |

**A policy**: `approvers_min` (1..255) and `rules`, in order, each `{selector, target,
protective}`. `selector`: `{terms: [...]}`, each term `{key, value}` (equals) or `{key}`
(exists); no terms is every object. `target`: `copies` (each `{level: site|device|volume,
media: <media_kind> or null, count}`), `offline_min`, `off_site_min`, `retain_for_ms` (or null),
`leave` (`{place, not_before_ms, copies_elsewhere}` or null). A `protective` rule may not leave a
place, and nothing is removed from an object it matches.

**An outcome** (the engine's `GovernOutcome`): `facts` (journaled), `approvals` (`{object,
place}` authorized for removal), `left_out` (`{object, reason}`).

**A dry run** (the engine's `DryRunReport`): `facts`, `objects_touched`, `bytes_touched`,
`copies_removed`, `objects_removed_everywhere`, `bytes_freed`, `left_out`, and `before` and
`after`, each `{objects, bytes, meeting, short_of_copies, short_of_media, short_of_off_site}`.

**Why an object is left out** (closed, the engine's `LeftOutReason`): `unknown_object`,
`unknown_place`, `held`, `protected`, `no_retention`, `retention_not_ended`,
`already_authorized`, `too_few_approvers`, `copy_unreachable`, `no_copy_there`,
`offline_only_place`, `leave_not_yet`, `too_few_copies_elsewhere`, `no_offline_copy_elsewhere`,
`below_policy`, `nothing_to_remove`. Why a copy was left by an authorized removal: `unreachable`,
`offline_only`.

**A certificate**: `object`, `public_key` (64 hex), `bytes` (hex of the signed certificate,
which `verify` takes back), and `body`, the signed fields as the engine's `CertificateBody` has
them (completed from it when the feature is built).

**Named holds and the holds of 3.4.** The wire names of 3.4 stay; with feature `holds_named`
they map to the engine's `SetHold` / `ReleaseHold`:

| Wire (3.4) | Engine |
|---|---|
| `name` (optional, new; default `<kind>-<hold>`) | `name` (`HoldName`) |
| `object` | `scope: Object(object)` |
| `selector` (new, instead of `object`) | `scope: Selector(LabelSelector)`; feature `holds_selector` |
| `person` | `by` (`PersonId`) |
| `reason` | `reason` |
| `kind`, `set_ms`, `until_ms`, `hold` | kept by the daemon beside the engine's hold; `until_ms` releases nothing by itself |

Errors of governance: `policy_invalid` (400; `details.problem`), `selector_invalid` (400),
`unknown_object` (404), `hold_exists` (409), `unknown_hold` (404, for the engine's
`HoldNotFound`), `too_many_holds` (409), `too_many_approvers` (400), `certificate_unreadable`
(400), `certificate_bad_key` (400), `certificate_bad_signature` (422),
`certificate_untrusted_key` (422), `certificate_key_unfit` (503: the daemon's signing key file
is missing, unreadable, on a place, or of the wrong form; the operator fixes it).

### 3.9 Configuration, live (B for the archive's settings; R for places and the coming settings)

Every setting can be read, and the live ones changed without restarting the daemon.

| | Method and path | Request | Result |
|---|---|---|---|
| B | `GET /v1/config` | | `settings`, sorted by `key`: `{key, value, default, min, max, live, source}`. `min`/`max` are null for a setting that is not a number (`allowed` then lists its values); `live` is true when a change takes effect without a restart; `source` is `default`, `file` (the operator's configuration) or `changed` (by `PATCH`). Also `places` (as `GET /v1/places`, with `live: false` per place field in 1.0.0) |
| B | `PATCH /v1/config` | `settings` (`{key: value, ...}`), `person`, `reason` (both required); an idempotency key | `changed`: `[{key, old, new}]`, sorted by key; nothing when every value was already so |
| R | `POST /v1/places` | `action` (`add` \| `describe` \| `retire`), `place`, and for `add` and `describe`: `root`, `site`, `device`, `volume`, `can_hold`, `offline`, `check_age_days`, `media_kind`; `person`, `reason` | the place as `GET /v1/places` shows it. Feature `places_live` |

A `PATCH` is checked **as a whole** before anything changes: an unknown key, a value of the
wrong type or outside its range, or two settings that do not fit together (for example
`hold_ms > wish_deadline_ms`) answer `400 config_invalid` with `details.problems`, a list of
`{key, problem}` where `problem` is `unknown_key`, `wrong_type`, `out_of_range` (with `min` and
`max`), `not_live` or `mismatch` (with `rule`, the engine's words); nothing is changed. A valid
change is written to the daemon's configuration journal (`<home>/api/config.jsonl`: who, why,
when, old and new values, append only) before it takes effect, is kept across restarts, and
writes the event `config.changed` (`person`, `reason`, `changes: [{key, old, new}]`, and the
idempotency key). The archive's settings take effect by the daemon reopening the archive from
its files, which takes a moment and needs no restart; work in hand finishes first.

Settings in 1.0.0 (the engine's `SettingsDraft`, with the engine's own defaults and ranges):

| Key | Live | Notes |
|---|---|---|
| `copies_target` | yes | copies wanted per object |
| `count_level` | yes | `site` \| `device` \| `volume` |
| `removal_devices_min`, `removal_other_sites_min` | yes | never below guarantee 5's floor |
| `hold_ms`, `hold_margin_ms`, `wish_deadline_ms` | yes | |
| `check_lead_ms`, `scan_idle_ms`, `scan_batch_max` | yes | |
| `journal_copies_min`, `journal_batch_facts_max`, `write_attempts_max` | yes | |
| `window_entries_max`, `queue_slots_max`, `incoming_slots_max`, `places_max`, `domain_nodes_max` | yes | table sizes, applied when the archive reopens |
| `events_kept`, `keys_kept` | no | the API's own; read at start |
| `place.<id>.check_age_days`, `place.<id>.can_hold`, `place.<id>.offline` | no in 1.0.0 | fixed once the place is declared in the journal; changed live with feature `places_live` |

Reserved keys (answer `not_live` with feature named in `details` until their branches merge):
`allow_unreachable_override` and `approvers_min` (governance), `groups_max` (queries),
`place.<id>.media_kind` and device groups (media), `bandwidth_bytes_per_s` and windows (jobs).

## 4 Error codes

A closed set; each maps to one HTTP status. The same codes are the variants of the typed error
of the Smriti library (`SmritiError`), written in lowercase with underscores. A new code is
added only with a new feature, and an older host treats an unknown code by its HTTP status.

| Code | HTTP | Retryable | Meaning | Next |
|---|---|---|---|---|
| `unauthorized` | 401 | no | Token missing or wrong. | Read the token file again. |
| `bad_request` | 400 | no | Body not JSON, a field missing or of the wrong type, a value out of range; `details.field` names it. | Fix the request. |
| `idempotency_key_missing` | 400 | no | A command without `Idempotency-Key`. | Add one. |
| `idempotency_key_reused` | 422 | no | Same key, other body. | Use a new key for a new command. |
| `path_invalid` | 400 | no | Not absolute, or has `..`. | Send an absolute path. |
| `path_not_allowed` | 403 | no | Outside the configured roots. | Use a path under a root, or ask the operator. |
| `not_found` | 404 | no | No such endpoint. | Check the path and `/v1`. |
| `method_not_allowed` | 405 | no | Wrong method for the path. | Use the method in section 3. |
| `body_too_large` | 413 | no | Body over 1 MiB. | Split the request. |
| `unknown_object` | 404 | no | No such object. | Check the id; offer it first. |
| `unknown_place` | 404 | no | The daemon was not opened with this place. | Check the id or the daemon's configuration. |
| `unknown_job` | 404 | no | No such job. | List jobs. |
| `unknown_hold` | 404 | no | No open hold has this number. | List holds. |
| `unknown_domain` | 404 | no | No domain node has this number. | Read `GET /v1/places`. |
| `too_many_groups` | 409 | no | A grouping query met more than 4,096 groups. | Group by another key. |
| `policy_invalid` | 400 | no | The policy breaks a rule; `details.problem`. | Fix the policy. |
| `selector_invalid` | 400 | no | The label selector breaks a rule. | Fix the selector. |
| `hold_exists` | 409 | no | A hold of this name and scope is open. | Use another name, or release it. |
| `too_many_holds` | 409 | no | The holds are at their limit. | Release holds first. |
| `too_many_approvers` | 400 | no | More approvers than a removal takes. | Name fewer. |
| `certificate_unreadable` | 400 | no | Not the bytes of a certificate. | Send the certificate's bytes. |
| `certificate_bad_key` | 400 | no | The certificate's key is not a valid key. | Check the certificate. |
| `certificate_bad_signature` | 422 | no | The signature does not match. | The certificate was changed. |
| `certificate_untrusted_key` | 422 | no | Signed by another key than the trusted one. | Check the trusted key. |
| `certificate_key_unfit` | 503 | yes | The daemon's signing key file is missing, unreadable, on a place, or of the wrong form. | The operator fixes the key file. |
| `override_not_allowed` | 409 | no | `unreachable_override` was sent while `features.allow_unreachable_override` is false. | Bring the copies back, or ask the operator to allow overrides. |
| `config_invalid` | 400 | no | A configuration change does not pass the check; `details.problems`. Nothing changed. | Fix the values. |
| `file_unreadable` | 422 | yes | The offered file cannot be read. | Check the file and its permissions. |
| `digest_mismatch` | 422 | no | The file's SHA-256 is not the `sha256` given. | Hash again; the file may have changed. |
| `escrow_missing` | 409 | yes | Places are sealed and the tenant's key-encryption key (the `tenant` label's, else the archive's) has no confirmed escrow, or no key yet. | `smriti seal-key tenant new` / `tenant escrow`, then offer again. |
| `key_refused` | 409 | no | The key ring refused; `details.reason` says why (`tenant_mismatch`: the object's key is another tenant's; `key_destroyed`; ...). | Read `details.reason`. |
| `refused` | 409 | no | The archive refused the command; `details.reason` says why (`offline_only`, `already_decided`, `not_accepted`, ...). | Read `details.reason`. |
| `paused` | 409 | yes | The daemon is paused. | `POST /v1/resume`, then send again. |
| `job_finished` | 409 | no | The job had ended. | Nothing to cancel. |
| `stopped_for_person` | 409 | no | The journals' merge stopped for a person. | Resolve the conflicts (section 3.7). |
| `conflict_choice_not_allowed` | 409 | no | Not one of the conflict's choices. | Pick from `choices`. |
| `no_such_conflict` | 404 | no | No open conflict has this id; `details.open`. | List the conflicts. |
| `not_only_corrections` | 409 | no | `keep_both` where a reading adds facts other than corrections. | Pick another choice. |
| `no_sound_reading` | 409 | no | The chosen place has no sound reading; `details.sound_at`. | Pick a place in `sound_at`. |
| `restore_source_unfit` | 409 | no | The folder to restore from has no sound reading of the record, or is not a place. | Give another folder. |
| `already_resolved` | 409 | no | Resolved before with another choice. | Read the conflict's `decision`. |
| `cursor_too_old` | 410 | no | The cursor is not in the kept window: older than `oldest_seq`, ahead of `last_seq`, or from another `stream`; `details.reason` is `older`, `ahead` or `other_stream`. Never a partial list. | Read `GET /v1/status` and follow from its `last_seq`. |
| `busy` | 503 | yes | Full for now (queues full, or the request waited 30 s without starting; it was not carried out). `details.retry_after_ms`. | Send again later, same key. |
| `unavailable` | 503 | yes | The archive is not open (starting, or stopped by a fault). | Wait; read status. |
| `not_built` | 501 | no | Reserved in this version; `details.feature` names it. | Check `features` in status. |
| `internal` | 500 | yes | The daemon met a broken rule of its own; it reopens the archive from its files. | Send again with the same key. |

## 5 Events

Events are numbered from 1, one by one, without holes, and never renumbered: a number names one
event for the life of the stream. The stream is kept on the daemon's disk and survives
restarts; its id (`stream`, a UUID) changes only if the daemon's event file is lost and made
again, and then numbers start again at 1 (a host that sees another `stream` treats its cursor
as too old). The daemon keeps at least the last 100,000 events (configurable); older ones are
dropped from the front.

### Reading

`GET /v1/events?after=<seq>&limit=<n>&wait_ms=<ms>`

- `after`: the last number the host has handled; `0` for the start.
- `limit`: 1..1,000, default 500.
- `wait_ms`: 0..60,000, default 30,000. With no event after `after`, the daemon waits up to
  this long for one (long poll), then answers with an empty list.
- Answer: `stream`, `events` (ascending, consecutive, starting at `after + 1`), `last_seq`,
  `oldest_seq`. The next request uses the `seq` of the last event handled.
- `after` below `oldest_seq - 1` or above `last_seq`: `410 cursor_too_old`, never a partial list.

A host keeps its cursor (and `stream`) in its own storage after handling each batch; after any
restart of either side it reads on from there.

`GET /v1/events/stream?after=<seq>` (R, feature `events_sse`): the same events as Server-Sent
Events, `id:` being the seq, honouring `Last-Event-ID`.

### Event shape

```json
{ "seq": 42, "at_ms": 1798200000000, "kind": "object.accepted", "data": { "object": "…", "copies": 2 } }
```

`kind` is a stable string from the closed set below; new kinds come only with new features,
and a host ignores kinds it does not know. Every event caused by a command carries, in `data`,
`idempotency_key` and `person` (null when the command gave none); events of the daemon's own
background work carry neither.

| Kind | Built | `data` (besides `idempotency_key`, `person`) |
|---|---|---|
| `daemon.started` | B | `epoch`, `daemon_version`, `stream` |
| `daemon.paused`, `daemon.resumed` | B | `reason` |
| `object.offered` | B | `object`, `path`, `labels` |
| `object.accepted`, `object.already_accepted`, `object.not_accepted` | B | `object`, `valid_copies`, `job` (for adopt; else null) |
| `place.attached`, `place.detached` | B | `place` |
| `hold.set` | B | `hold`, `object`, `kind`, `reason`, `until_ms` |
| `hold.released` | B | `hold`, `object`, `reason` |
| `config.changed` | B | `reason`, `changes` (`[{key, old, new}]`) |
| `removal.approved` | B | `object`, `place`, `approvers`, `reason` |
| `job.queued` | B | `job`, `kind`, `items` (count) |
| `job.started` | B | `job`, `kind`, `resumed_after_restart` |
| `job.item` | B | `job`, `index`, `object`, `destination` or `path`, `result`, `reason` |
| `job.cancelled` | B | `job` |
| `job.finished` | B | `job`, `state`, `counts` |
| `archive.counts` | B | the `counts` of status, written when they change after background work |
| `copy.verified`, `copy.damaged`, `copy.missing`, `copy.removed` | R | `object`, `place`, `checked_ms` |
| `conflict.resolved` | B | `conflict`, `choice`, `already` |
| `conflict.opened` | R | `conflict`, `kind` |
| `volume.recognized`, `volume.unknown` | R | `place` or `path` |
| `policy.applied` | R | `policy`, `dry_run` |
| `drill.finished` | R | `job`, `record` |
| `correction.made` | R | `object`, `field`, `reason` |

## 6 Features

`features` in `GET /v1/status` maps each name to `true` when built in the running daemon.

| Feature | 1.0.0 |
|---|---|
| `status`, `query_ids`, `objects_list`, `offer`, `adopt`, `places_attach`, `holds`, `approvals`, `fetch`, `jobs`, `cancel`, `pause`, `events` | built |
| `places_list`, `protection`, `holds_list`, `job_progress`, `conflicts`, `config` | built |
| `media`, `volumes`, `corrections` | built |
| `policy`, `approvals_n`, `retention`, `due_list`, `removal_certificates` | built |
| `labels`, `at_risk`, `query_labels`, `places_s3`, `places_http`, `encryption`, `decision_audit`, `head_anchor`, `views`, `share_lock`, `places_live`, `holds_named`, `holds_selector`, `job_priorities`, `job_windows`, `bandwidth_cap`, `health_gate`, `telemetry`, `drill`, `events_sse`, `grpc` | reserved |

`features.allow_unreachable_override` is a setting, not a feature: true only when the operator
allows a removal to go on with unreachable copies (default false).

For `adopt`, `progress.total` and `bytes_total` stay null while the tree is walked.

## 7 A host's loop

1. Read the token file; dial the socket (or the address in `api.address`).
2. `GET /v1/status`. If the kept `stream` differs, or there is none, take `last_seq` as the cursor
   after reconciling from status and query.
3. Loop on `GET /v1/events?after=<cursor>`; handle each event; store the cursor.
4. Send commands with a fresh idempotency key each, stored before sending, so a command whose
   answer was lost is sent again with the same key.
5. On `cursor_too_old`: go to step 2.
