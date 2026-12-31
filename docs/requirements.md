# Requirements of smriti-core

Numbered and testable. Every requirement is covered by at least one test that carries its id in a
`// covers:` comment; `cargo xtask check` fails when one has none, and `cargo xtask trace` prints
the table from requirement to test. Guarantee numbers are those of [guarantees.md](guarantees.md).

## 1 No silent loss
| Id | Requirement |
|---|---|
| REQ-LOSS-001 | Every accepted object has an index entry from its receipt on, whatever happens to its copies; no fact ever removes an entry or a copy record. |
| REQ-LOSS-002 | A copy's state changes only by a fact, and a fact about a copy wins only over an older one: a missing copy is revived only by a check that began later. |
| REQ-LOSS-003 | A place that does not answer, or is away, gives no outcome: its copies are never marked missing; only a place that answered "not found" makes a copy missing. |
| REQ-LOSS-004 | A removed copy is a permanent tombstone: no later read revives it. |
| REQ-LOSS-005 | A copy that a place cut short after it was counted (one kind of object silently refused) is found by the routine check, recorded as damaged and never counted again; the object is repaired elsewhere. |
| REQ-LOSS-006 | A person's request to check a place (`CheckPlace`) makes every copy there read before the request due at once: each is read by the ordinary check path, and a damaged or missing copy is recorded by the archive without waiting for its routine check; an unknown place is refused. |

## 2 Accepted means durable
| Id | Requirement |
|---|---|
| REQ-DURABLE-001 | The receipt of a copy is given only after: temporary file written, flushed, published without replacing, folder flushed, read back with the right hash, and the journal record holding its facts committed. |
| REQ-DURABLE-002 | A failed flush makes the content unknown: the write starts again from its source with a new temporary file, never retried on the same file. |
| REQ-DURABLE-004 | A place that answers success but silently cuts short every object of one kind gives no receipt and no counted copy for that kind: the read-back's hash finds it before the receipt. |
| REQ-DURABLE-003 | An object is accepted (its first receipt marked `first`) only when its first copy is durable; an object no place could take is reported as not accepted. |

## 3 The original is never replaced
| Id | Requirement |
|---|---|
| REQ-ORIGINAL-001 | No wish writes over an existing file; an existing name with other bytes is a mismatch, recorded as a damaged copy, never replaced. |
| REQ-ORIGINAL-002 | A damaged copy is moved aside and kept, never deleted, before the place is written again. |
| REQ-ORIGINAL-003 | A derived object is a new object linked to its origin; a correction of the link changes nothing of either object's bytes. |

## 4 Copies counted by what fails together
| Id | Requirement |
|---|---|
| REQ-COUNT-001 | A copy counts once per distinct domain node at the counting level, and only if verified within its place's maximum check age. |
| REQ-COUNT-002 | Two folders on one device, or a place whose domain path is not declared, add nothing to the count at the device level. |
| REQ-COUNT-003 | Repair writes the next copy only to a place on a node no fresh copy covers, by the plain rule: lowest place id; fewest valid copies first, then the oldest check, in the scan order. |
| REQ-COUNT-004 | Several disks declared as one device (striped, mirrored, parity or spanned) count once at the device level, and repair never writes a second copy onto one group; a disk joins one group once, at its device's site; a group's device is no disk, and a disk heads no group; a declaration that does not fit is refused. |

## 5 Removal needs proof
| Id | Requirement |
|---|---|
| REQ-REMOVE-001 | A copy is removed only with a person's recorded approval, no hold of a person on the object, and witnesses: intact copies on at least `removal_devices_min` distinct other devices, at least `removal_other_sites_min` of them at another site; the settings check refuses weaker rules. |
| REQ-REMOVE-002 | A witness place that can hold is held for a duration on its own clock and checked after the hold began; the removal's last moment is the earliest hold's start (as asked) plus its duration less the margin. |
| REQ-REMOVE-003 | A holder's restart (a new boot number) makes its holds unknown: the removal waits for fresh holds and a removal already asked is forgotten. |
| REQ-REMOVE-004 | A witness place that cannot hold is checked in the removal and journaled as a witness before the removal is asked; a copy that is a witness is not removed. |
| REQ-REMOVE-005 | Removal from a place declared offline-only is refused at the door. |
| REQ-REMOVE-006 | Two removals that race at places that hold never leave fewer copies than the rule. |
| REQ-REMOVE-007 | No Remove wish leaves before every fact it rests on (the approval, the witnesses, the witness copies as checked) is durable in the journal: a power cut at that moment never leaves a copy gone without the journal saying why. Proved by a directed test that holds back the journal's answers, and in the simulator at every Remove wish against the durable journal records in the files (not the archive's own counter). |
| REQ-REMOVE-008 | A copy that an open removal counts on as its witness (journaled, at a place that cannot hold) is not removed while that removal is open; its own removal starts only once the other has ended. Proved by a directed test, and in the simulator, where a person now and then approves removing a witness copy, with crashes in between, judged by the copy count after every removal. The guard (`witness_of_open_removal`) is defence in depth: with one writer, approvals run in order, one removal of an object at a time, and a removal's witness records go when it ends, so no reachable state asks for such a copy; a unit test pins the guard itself. |
| REQ-REMOVE-009 | A witness whose hold was lost (a holder restart, a hold run out) and taken again counts only after a check that began after the new hold: no Remove rests on a check from before it. Proved by a directed test, and in the simulator at every Remove wish: every place holding the object was checked after its latest hold began, by the stores' own record. The check is forgotten in three places, each pinned by its own unit test: asking a hold again (`hold_asked`), a hold granted (`hold_taken`) and a holder's restart (`holds_lost`). They are defence in depth for one another: any one alone keeps the rule on every reachable path, since a removal blocked long enough for a hold to run out leaves the window and is planned afresh. |

## 6 The files are enough
| Id | Requirement |
|---|---|
| REQ-FILES-001 | The index folded from committed facts equals, byte for byte, the index rebuilt from the journals in the places' files alone. |
| REQ-FILES-002 | Object records, the place table, facts and records have one canonical encoding, and the strict decoder takes back only that encoding. |

## 7 History survives a restore
| Id | Requirement |
|---|---|
| REQ-HISTORY-001 | Journals are merged by (record number, writer); an old disk's shorter journal is a prefix and the newest wins; corrections made after the old disk was saved hold after it is restored. |
| REQ-HISTORY-002 | Readings of one record that differ stop the merge for a person; an edited or torn reading is left out with a failure. |
| REQ-HISTORY-003 | A record whose writer's record before it is missing everywhere is a gap: it and what follows are held, and the merge stops for a person, who resumes under a new writer; new records number past every record seen. |

## 8 No starvation
| Id | Requirement |
|---|---|
| REQ-STARVE-001 | The scheduler serves the classes in an interleaved cycle by their shares; an item at queue position k of a class with share s in a cycle of L turns is served within ceil((k + 1) / s) × L turns. |
| REQ-STARVE-002 | Under a stream of new work, the longest wait of every class stays within its stated bound, and it is shown. |
| REQ-STARVE-003 | A request to check a place with many copies comes in through a person's requests, a bounded queue filled by a scan in steps: under a stream of new work every class stays within its bound, and every copy at the place is read. |

## 9 Every stop is survivable
| Id | Requirement |
|---|---|
| REQ-STOP-001 | After a crash at any step the archive opens from the files, and every guarantee holds afterwards. |
| REQ-STOP-002 | Wish ids carry the run's epoch: an answer to a wish of an earlier run is refused; temporary files of earlier runs are cleaned when a place attaches. |

## 10 Bounded
| Id | Requirement |
|---|---|
| REQ-BOUND-001 | Settings are checked against ranges and against each other, every problem reported at once. |
| REQ-BOUND-002 | The window, the queues, the places and the journal's batch never pass their budgets; a full queue refuses with a typed answer. |
| REQ-BOUND-003 | The core's memory does not grow with the number of objects accepted. |
| REQ-BOUND-004 | A host's request to check one copy (`Command::CheckCopy`) is held in a list bounded by the person's queue, and ends when that copy's check is answered, when its object leaves the window (whether or not a check could come: unknown, withdrawn, no copy there, removed, the place away, the check failed), or when its place goes away; so requests no check can answer never fill the list. A request does not survive a restart: the list starts empty, and the routine check finds what a request would have. |

## 11 Nothing throws
| Id | Requirement |
|---|---|
| REQ-THROW-001 | No sequence of commands, answers and moments makes a step panic or end in an internal fault. |
| REQ-THROW-002 | Random bytes given as journal records or to any decoder give typed errors, never panics. |

## 12 Keeps working
| Id | Requirement |
|---|---|
| REQ-WORK-001 | Every wish has a deadline and is given up at it; the step names the next deadline. |
| REQ-WORK-002 | A place that fails every wish does not stop the work at other places. |
| REQ-WORK-003 | A moment earlier than the last counts as the last. |
| REQ-WORK-004 | A journal record every place refuses (full, or failing) is not sent again at once: it waits a pause of 1 s that doubles with each failed round of appends (a round counts once, however many places refused in it), at most 60 s, which the step names among its deadlines; a host that steps sooner causes no extra append. A place attached again, or a new one, ends the pause at once. Facts that come meanwhile wait in the journal's bounded batch (`journal_batch_facts_max`); when it is full, commands that would add facts are refused typed (`JournalBusy`), never hung, and an offer answered meanwhile brings no receipt. Once a place takes the record, it commits and the work goes on. |
| REQ-WORK-005 | With every place full and copies waiting, the engine comes to rest: `run_until_idle` returns, the work per minute is bounded by the repair scan's pause (each pass tries each waiting copy once), and an adopt with the engine's home and places on one full file system returns; once space is free, the waiting copies are made without a restart. |

## 13 Action faults don't halt
| Id | Requirement |
|---|---|
| REQ-HALT-001 | A failed wish becomes an entry in the step's failures and the step completes. |

## 14 Atomic
| Id | Requirement |
|---|---|
| REQ-ATOM-001 | A step that meets an internal fault gives out no event and no wish, and every later command answers with the fault; the archive opens again from its files at the state before. |

## 15 Idempotent
| Id | Requirement |
|---|---|
| REQ-IDEM-001 | An answer sent twice counts once; an object offered twice is written once; a known object offered again is not written again. |

## 16 One step at a time
| Id | Requirement |
|---|---|
| REQ-ORDER-001 | Answers in any order are taken; records commit in number order and receipts follow commits. |

## Media, offline marks and labels
| Id | Requirement |
|---|---|
| REQ-ATTR-001 | A place's medium (a closed set; `Unknown` until declared) and offline mark are declared by a journaled fact; a later declaration replaces the earlier one, the same one again is `AlreadyHad`, and a place not declared is refused. |
| REQ-ATTR-002 | The facts of earlier versions keep their encoding byte for byte, and a journal written without the new facts reads back with every medium unknown and no place offline. |
| REQ-ATTR-003 | The 3-2-1 picture of an object counts only copies verified within their place's age, once per distinct node at the counting level: copies at least 3, kinds of medium at least 2 (one kind per node, the lowest declared; unknown is no kind), at least one copy offline or copies at two sites; kinds and offline copies never outnumber the copies. |
| REQ-LABEL-001 | Labels are key and value strings within their limits (at most 32 per object and per change, keys of 1 to 64 bytes of `a-z0-9._-` starting with a letter or a digit, values of 1 to 256 bytes without control characters); a change outside them is refused with a typed problem, and random bytes read as one give typed errors. |
| REQ-LABEL-002 | A change of labels is a journaled fact that sets and unsets keys; the fold applies changes in journal order, skips one that would leave more than 32 labels, and the journal keeps every change. |

## Types, encoding, display and simulation
| Id | Requirement |
|---|---|
| REQ-TYPE-001 | An archive opens only from checked settings; ids and units do not mix. |
| REQ-CODE-001 | Numbers have one short form, and read back as written. |
| REQ-CODE-002 | Longer forms, cut input, bad versions and out-of-order entries are refused. |
| REQ-RISK-001 | The loss-risk number is fixed-point, in parts per billion, shown as nines. |
| REQ-RISK-002 | The loss-risk number steers nothing: changing every rate changes no wish and no event. |
| REQ-SIM-001 | The simulator runs seeded worlds with sticky faults of media, places, clocks, people, holders and the engine, checking every guarantee after every step and printing the seed on failure. |
| REQ-SIM-002 | A fault atlas never destroys every copy of an accepted object or every copy of a committed record. |
| REQ-SAME-001 | The same seed gives the same bytes. |

## Places (smriti-store)

Tests are in `crates/smriti-store/tests/folder_contract.rs`; the contract checks are in
`crates/smriti-store/src/contract.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-STORE-001 | A place never replaces a file: `put_new` on an existing key refuses with `Exists`, says whether the existing bytes equal the offered ones, and leaves the original unchanged. | contract `create_only` |
| REQ-STORE-002 | A receipt's SHA-256 and size are those of the bytes offered, and equal the bytes read back by the final name; `get` and `head` agree with it. The receipt says what the read-back could see (`AfterCacheDropAdvice` or `PageCache`); it never claims the medium was read. | contract `read_back`; `the_probe_measures_the_folder` |
| REQ-STORE-003 | The receipt is given only after: temporary file written → fsync → no-replace rename (or link, then unlink) → folder fsync → read-back compared. A crash after any step leaves the key either absent (before the final name) or present with the offered bytes (after it); writing again then succeeds or reports the same bytes. | contract `crash_points`; `the_receipt_comes_only_after_every_step` |
| REQ-STORE-004 | A failed fsync (of the file or of its folder) gives no receipt and leaves no file at the key; the content counts as unknown and is written again from its source, never trusted after a retried fsync. | contract `fsync_failure` |
| REQ-STORE-005 | A hold is a duration measured on the holder's own monotonic clock. A held key cannot be removed; a removal at or after its deadline (on the place's clock) is refused; a removal in time is done once, then reported as already absent. | contract `hold_and_remove` |
| REQ-STORE-006 | After the holder restarts (a new instance), its earlier tickets answer `Unknown`, never `Ended`. | contract `hold_unknown_after_restart` |
| REQ-STORE-007 | A clone is a reflink or a typed refusal; a refused clone leaves nothing at the destination and never falls back to copying (`copy_file_range` is never used). A clone into the place itself is refused. | contract `clone_or_refuse`; `a_clone_into_the_place_itself_is_refused` |
| REQ-STORE-008 | A listing visits every key under a prefix once, in component-wise byte order, with its size, and can be stopped by the visitor. | contract `listing` |
| REQ-STORE-009 | Temporary files left by a crash are found and removed by a sweep, which is always safe because receipts name only final keys; a restart that reuses an instance number still writes. | `the_sweep_removes_what_a_crash_left`; `a_restart_with_the_same_instance_number_still_writes` |
| REQ-STORE-010 | A probe measures reflink, no-replace rename, folder fsync, cache-drop advice and the cost of fsync (min, median, max of timed 4 KiB writes), and cleans up after itself. | `the_probe_measures_the_folder` |
| REQ-STORE-011 | Memory of a listing is bounded: a folder with more entries than the configured bound is refused with a typed error, never read whole. | `a_folder_larger_than_the_bound_is_refused` |
| REQ-STORE-012 | A place is known by the UUID written on it, not by its path: it opens after being moved; a folder that is already a place cannot be made one again; a folder without the id is not a place. | `a_place_is_known_by_its_id_not_its_path` |
| REQ-STORE-013 | On a file system that shares extents, the probe finds reflink, a clone succeeds with the same bytes, and changing the clone leaves the original unchanged. | `a_clone_succeeds_and_shares_on_a_reflink_file_system` (`tests/reflink.rs`, ignored; run with `SMRITI_REFLINK_DIR` on such a file system) |

## Layouts (smriti-layout)

Tests are in `crates/smriti-layout/tests/native.rs`, `adopt.rs` and `adopt_large.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-LAYOUT-001 | Native object folders follow OCFL storage extension 0004 with sha256, tuple size 3 and 3 tuples; an object's identifier is the lowercase hex of its SHA-256. | `object_folders_follow_extension_0004` |
| REQ-LAYOUT-002 | A native store declares itself (`0=smriti_store_1`, `ocfl_layout.json`, the extension's `config.json`) and carries a human-readable spec (`smriti_store_1.md`); writing them again is harmless. | `a_store_declares_itself_and_carries_its_spec` |
| REQ-LAYOUT-003 | A native object is written once: bytes, declaration, canonical manifest, then the manifest's sidecar last; repeating the write is harmless; a manifest with other facts is a mismatch, never a replacement. | `an_object_is_written_once_and_read_back_with_its_manifest`; `a_manifest_is_never_replaced` |
| REQ-LAYOUT-004 | An object without its sidecar is unfinished and never counted: bytes that do not hash to the promised id, or a crash before the sidecar, leave it unfinished; a later complete write finishes it. | `bytes_that_do_not_hash_to_the_id_leave_an_unfinished_folder`; `a_crash_before_the_sidecar_leaves_an_unfinished_object_that_a_rewrite_completes` |
| REQ-LAYOUT-005 | The native listing is rebuilt from the store's files alone, streamed, and is the same bytes on every run; unfinished and unreadable folders are listed as such. | `the_native_listing_is_rebuilt_from_files_the_same_every_time` |
| REQ-LAYOUT-006 | Adoption walks `<root>/<source>/<group>/<file>` one group at a time in byte order of names, reports every data file, and can be stopped by the visitor. | `every_data_file_is_adopted_with_its_whole_file_hash`; `a_walk_can_be_stopped` |
| REQ-LAYOUT-007 | An adopted object's identity is the SHA-256 of the whole file, computed by the adapter; a whole-file hash stated by its manifest is compared and a difference reported, never trusted. | `every_data_file_is_adopted_with_its_whole_file_hash` |
| REQ-LAYOUT-008 | The sender's own hash is kept as a named foreign digest under the configured method name and checked only when a checker for that method is given. | `the_sender_hash_is_kept_by_name_and_checked_only_with_a_checker` |
| REQ-LAYOUT-009 | `_incoming/`, `_journal/`, `_status/` and `_bin/` (configurable) are skipped as data; files outside a group, folders inside a group, links, special files and non-UTF-8 names are reported, not adopted; links are never followed; a manifest without its file is reported as an orphan. | `non_data_folders_and_strays_are_reported_not_adopted`; `links_are_never_followed` |
| REQ-LAYOUT-010 | Adoption never moves, renames or writes anything in the adopted tree. | `adoption_never_writes_into_the_tree` |
| REQ-LAYOUT-011 | The adopted listing is rebuilt from the files alone and is the same bytes on every run and on every copy of the same tree. | `the_listing_is_the_same_on_every_run_and_every_copy`; `adopt_2000_files_under_the_memory_cap` |
| REQ-LAYOUT-012 | Memory of an adoption is bounded by one folder's names per level: a folder with more entries than the configured bound is refused with a typed error. | `a_group_larger_than_the_bound_is_refused` |
| REQ-LAYOUT-013 | Adopting an invented tree of 100,000 files stays under 64 MB of peak resident memory, measured in a child process (`VmHWM`). | `adopt_2000_files_under_the_memory_cap`; `adopt_100k_files_under_the_memory_cap` (ignored by default; run with `--ignored` on the build box) |

## Sync between engines (smriti-sync, and the core's compare wish)

Tests are in `crates/smriti-sync/tests/` (`comparison.rs`, `transfer.rs`, `simulation.rs`,
`core_loop.rs`, `nothing_throws.rs`), the crate's unit tests, and
`crates/smriti-core/tests/compare.rs`. The promises are in [guarantees.md](guarantees.md).

| Id | Requirement |
|---|---|
| REQ-SYNC-001 | An element's walk through the coded cells starts at cell 0 and thins out as about `1 / (1 + i / 2)`, computed in integers only, so both engines place it alike on every machine; a cell holding one element alone is pure and gives it up, a mixture never. |
| REQ-SYNC-002 | An element is the object id and the 8-byte compared state; it reads back as written, and a state byte that names no presence is refused. |
| REQ-SYNC-003 | A comparison that ends `Decoded` names exactly the symmetric difference of the two snapshots, each pair with the side that holds it, whatever the line drops, repeats, delays, reorders or cuts; one that cannot decode ends `TooManyDifferences` and names nothing. |
| REQ-SYNC-004 | The cells on the line grow with the difference, not with the archive: at most 2 d + 8 cells peeled and 3 d + 16 cells sent for d differences, at a million objects as at a thousand. |
| REQ-SYNC-005 | The asker holds at most its budget of cells and elements for a part; a difference larger than the budget splits the id space in halves, each compared alone, so the heap stays bounded whatever the difference and the archive. |
| REQ-SYNC-006 | A comparison is pinned to both snapshots: when either set changes it starts again under a new session, and frames of the old one are ignored; two sets are never mixed. |
| REQ-SYNC-007 | An object is cut into power-of-two pieces, at most `pieces_max` of them; every piece proves against the root of a BLAKE3 tree bound to the object id, its size and its piece size, and a changed piece or proof does not. |
| REQ-SYNC-008 | No byte is taken unverified: a piece is written only after its proof against the root, in order; an object is accepted only when the SHA-256 of all its bytes is its id; a header whose piece size is not the agreed one is refused. |
| REQ-SYNC-009 | The same bytes are never sent twice: an object the asker holds is never pulled, a verified piece is never asked again, and the sender answers a request number once (a window of 128 numbers); a repeated or stale request is not served. |
| REQ-SYNC-010 | A transfer resumes after a cut from what it verified: a cut costs at most the pieces in flight, never a start from the first piece. |
| REQ-SYNC-011 | A difference is read as: to pull (held there, unknown here), missing there, lacking here or there (known on both, verified on one only), manifests that differ (for a person, never moved). |
| REQ-SYNC-012 | In the seeded simulation of a slow line with cuts, two engines with overlapping archives sync both ways and converge: only manifests that differ remain, no byte was written unverified, the asker stayed within its budget, and the piece bytes sent exceed the bytes needed only by pieces asked again after a loss or a bad proof. |
| REQ-SYNC-013 | Random, cut or damaged bytes give typed errors from the frame decoder; random frames make no state machine panic. |
| REQ-SYNC-014 | A real archive's compare wish is answered from its own index (`compare_entry`) over a line with faults; exactly the objects only the other engine holds are pulled, each once, and accepted by the usual safe write. |
| REQ-SYNC-015 | Every way a sync can stop is a variant of the closed enum `SyncStop` (a cut, a bad frame, a changed snapshot, too many differences, a bad piece, too many bad pieces, a peer that disagrees, a damaged whole, an object no longer held, manifests that differ), each with its path forward: retry, resume from a piece, give up, or ask a person; nothing panics and no error is a string. |
| REQ-SYNC-016 | The same two archives and the same line script give the same frames, the same transfers and the same result, byte for byte: the seeded simulation runs each seed twice and compares a digest of every frame sent and both final sets. |
| REQ-SYNC-020 | The core runs one comparison at a time: `Command::Compare` wishes a page of at most `COMPARE_PAGE_MAX` objects; each object is pulled; the next page is asked only when every pull of the page is answered; the end is a `Compared` event with the tally, complete or not; a page given up at its deadline ends the comparison incomplete. |
| REQ-SYNC-021 | A page over its limit, or not in id order after the last page, is refused as malformed and nothing of it is pulled. |
| REQ-SYNC-022 | The compared pair shows the manifest (size, origin, foreign digests) and presence (held, lacking, retired); withdrawal and holds are the engine's own and are not compared. |
## The folder place on CIFS (smriti-store)

Tests are in `crates/smriti-store/tests/cifs_semantics.rs` (and `folder_contract.rs` pointed at
the mount), run by `scripts/cifs-test.sh` in a privileged container; the measured result is in
[cifs.md](cifs.md).

| Id | Requirement | Tests |
|---|---|---|
| REQ-CIFS-001 | On a CIFS mount (SMB 3.0) the folder place's contract is measured check by check and reported as holding or not; create-only and the read-back must hold. | `the_folder_contract_on_a_cifs_mount` |
| REQ-CIFS-002 | One folder used at once through its local path and through the mount stays one place: the same id, bytes written by one view read whole by the other, an existing name never replaced from either view, racing creates with exactly one winner, and equal listings. Holds do not cross instances: measured and reported, with the workaround in cifs.md. | `the_same_folder_through_its_local_path_and_the_mount_at_once` |

## The S3-compatible place (smriti-store)

Tests are in `crates/smriti-store/tests/s3_contract.rs` and
`crates/smriti-layout/tests/native_s3.rs`; they run against a local MinIO server started by
`scripts/s3-test.sh`, with a plain bucket and a bucket with object lock. Unit tests of the
signing, dates, XML and HTTP framing are in `crates/smriti-store/src/remote/`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-S3-001 | A bucket (or a folder of one) is a place known by the UUID written in its bookkeeping object; it cannot be made a place twice; a folder without the id is not a place. Opening refuses a store that does not refuse a second create (`RemoteFault::NoConditionalCreate`). | `the_s3_place_passes_the_whole_contract`; `a_place_is_known_by_its_id_and_cannot_be_made_twice` |
| REQ-S3-002 | `put_new` follows the recipe: spool written, hashed and fsynced â†’ `PUT` with `If-None-Match: *` (412 is `Exists`, with the existing bytes compared) â†’ `HEAD` confirms the size â†’ a fresh `GET` reads back and compares the SHA-256; the receipt comes after the last step. A crash after any step, and a failed spool fsync or confirmation, behave as at a folder: the whole contract passes. | `the_s3_place_passes_the_whole_contract` (all eight contract checks) |
| REQ-S3-003 | A listing pages through each level (`delimiter=/`), holds at most one level's names per depth, and visits keys in component-wise byte order, not the store's whole-name order; a level larger than the bound is refused. | `the_listing_is_in_component_order_not_the_stores_byte_order`; contract `listing` |
| REQ-S3-004 | Holds are durations in the instance's table, on its monotonic clock; with `StoreLock::LegalHold` the store also holds the object, and this instance lifts only its own legal hold after its hold ended; with `StoreLock::Retention` the store keeps it until the hold's end plus a margin. Removal deletes the exact version; a store-side lock refuses it with `Refusal::LockedAtStore`, also after a restart, until the lock passes. | `the_s3_place_with_legal_holds_passes_the_whole_contract`; `a_retention_lock_refuses_removal_even_after_a_restart_until_it_passes`; `a_legal_hold_of_another_instance_refuses_removal` |
| REQ-S3-005 | A probe measures, with a typed answer, whether the store refuses a second create, whether the bucket has object lock and whether it keeps versions; the place's capabilities report no reflink, rename, folder fsync or cache advice, and time small conditional creates. | `the_probe_tells_what_each_bucket_can_do` |
| REQ-S3-006 | Every request is signed with AWS SigV4, written in the crate (the documented example signature is reproduced); a wrong secret is a typed `RemoteFault::Status { status: 403, .. }`; `https://` is a typed `SchemeNotSupported`. | `the_documented_get_object_example`; `a_wrong_secret_is_a_typed_refusal`; `bad_endpoints_are_refused` |
| REQ-S3-007 | The native layout's keys are the object names verbatim under the place's root: an object laid out on the store sits at its OCFL path, deterministic from its SHA-256, and reads back committed. | `ocfl_paths_are_the_object_names_in_the_bucket` |

## Sealing: encryption at rest (smriti-store)

Tests are in `crates/smriti-store/tests/sealed_contract.rs` (folder) and `s3_contract.rs`
(S3), and the format's unit tests in `crates/smriti-store/src/seal/stream.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-SEAL-001 | Sealing is off unless a place is wrapped in `SealedPlace`; a sealed folder place and a sealed S3 place each pass the whole contract. | `the_sealed_folder_passes_the_whole_contract`; `the_sealed_s3_place_passes_the_whole_contract` |
| REQ-SEAL-002 | Each file is sealed on its own in 64 KiB chunks (format 2, REQ-SEAL-007). The identity stays the SHA-256 of the plain bytes: receipts, `head` and listings give plain sizes and hashes; the read-back opens the sealed file and compares the plain hash; the place holds no plain bytes. | `the_identity_is_the_plain_hash_and_the_place_holds_only_sealed_bytes`; `round_trips_at_chunk_edges` |
| REQ-SEAL-003 | The key comes from a host-given file that must not lie inside the place: a key file inside it, reached through `..` or through a link from outside, is refused with `SealFault::KeyOnSamePlace`; a malformed file with `KeyMalformed`. | `a_key_file_inside_the_place_is_refused`; `key_text_is_read_strictly` |
| REQ-SEAL-004 | A changed byte, a cut at a chunk boundary, a file moved to another key or object, a data key the host does not know, or an old file without its place key is refused by type (`Tampered`, `KeyUnknown`, `WrongKey`, `NotSealed`), never returned as plain bytes. | `damage_and_a_wrong_key_are_refused_by_type`; `changes_cuts_moves_and_wrong_keys_are_refused` |
| REQ-SEAL-005 | A seal key can be kept in an escrow bundle: the key sealed by XChaCha20-Poly1305 under a key derived by Argon2id from a person's passphrase, with the bundle's lines in clear (key id, cost, salt) as associated data. The bundle is written create-only and synced, never holds the key in clear, gives back the same key with the passphrase, and writes the same key file again (never over a file). | `a_bundle_gives_back_its_key_and_writes_the_key_file_again`; `a_bundle_reads_back_strictly` |
| REQ-SEAL-006 | A wrong passphrase, or a bundle changed in its clear lines, is refused with `WrongPassphrase` and nothing is written; a passphrase shorter than 12 bytes seals nothing (`PassphraseTooShort`). The bundle's key id is read without the passphrase: a bundle that is not there is `EscrowMissing`, one of another key `EscrowMismatch`, one inside the place `EscrowOnSamePlace`. No error, message or `Debug` text holds the passphrase. | `a_wrong_passphrase_or_a_changed_bundle_is_refused_and_never_named`; `a_bundle_missing_of_another_key_or_inside_the_place_is_refused_without_a_passphrase`; `a_passphrase_is_never_printed` |
| REQ-SEAL-007 | Format 2: a 64-byte header in clear (magic `smriti-sealed-2`, a random 16-byte data key id, a random 16-byte salt, a random 7-byte nonce prefix, the chunk size), then chunks sealed by AES-256-GCM under HKDF-SHA256(data key, salt); the nonce of chunk `i` is `prefix ‖ i ‖ last flag`, and the associated data binds the header, the owning object's id, the SHA-256 of the place key, `i` and the last flag. Two sealings of the same bytes differ; the data key never reaches the place. | `round_trips_at_chunk_edges`; `changes_cuts_moves_and_wrong_keys_are_refused` |
| REQ-SEAL-008 | Data keys are wrapped by AES Key Wrap (RFC 3394) under a key-encryption key: the RFC's 256-bit test vector holds, a wrapped key unwraps only under its own KEK and a changed byte is refused (`WrongKey`); a data key is wiped when dropped and never printed. | `a_wrapped_key_unwraps_only_under_its_own_kek` |
| REQ-SEAL-009 | Migration: a copy sealed in format 1 by a place's own key reads back plain (bytes, `head`, the plain hash of an existing copy) when the place is given that key; without it it is `WrongKey`; new files at the same place are sealed in format 2; a place given only its old key reads and refuses every write (`NoDataKeys`). | `an_old_sealed_copy_is_read_and_new_copies_are_sealed_in_format_two` |

## The read-only external place (smriti-store)

Tests are in `crates/smriti-store/tests/external_place.rs`, against a small HTTP server run
inside the test, and the schedule's unit test in `crates/smriti-store/src/external/check.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-EXT-001 | An external place is never written, held or removed by Smriti: `put_new`, `hold`, `hold_status` and `remove` are refused with `Refusal::ReadOnly` before anything is sent, a clone with `NotByThisPlace`; it carries the failure domain a person declared for it. | `every_write_hold_and_removal_is_refused_and_never_sent` |
| REQ-EXT-002 | Objects are found by a URL template (`{base}`, `{key}`, `{name}`), read by `GET` and sized by `HEAD`; a 404 is `NotFound`; only `GET` and `HEAD` are ever sent. | `objects_are_read_and_sized_through_the_template` |
| REQ-EXT-003 | A check compares the expected SHA-256 with a digest header (hexadecimal under a configured name, or RFC 9530 `Repr-Digest`) from `HEAD`, or hashes a full `GET`; it answers `Matches`/`Differs` with what it rests on, `Missing`, or `NoDigestHeader`, never a guess. | `checks_use_the_digest_header_or_hash_the_whole_object` |
| REQ-EXT-004 | A listing is read from a configured listing address (lines `<key> <size>`), bounded, and visited in component-wise byte order under a prefix; without an address it is refused with `Refusal::NotOffered`. | `the_listing_is_in_component_order_or_refused_when_not_offered` |
| REQ-EXT-005 | Checks follow a schedule on the checker's monotonic clock: an object is due when never checked or `every` has passed; the first check and every `full_every`-th are full `GET`s, the others use the digest header. | `the_schedule_is_deterministic` |

## The engine (smriti-engine)

Tests are in `crates/smriti-engine/tests/end_to_end.rs` and `large.rs`; they run on real folder
places on the build machine.

| Id | Requirement | Tests |
|---|---|---|
| REQ-ENGINE-001 | The engine carries out every wish of the core against folder places with the native layout and feeds each answer back: every adopted object gets a copy at every place that counts, recorded verified, whose bytes hash to its id, with its manifest and sidecar beside it. | `an_invented_tree_is_kept_at_three_places_and_read_back` |
| REQ-ENGINE-002 | Adopting a tree through the engine never writes into the tree; a file whose manifest states another whole-file or sender hash is held back, not offered. | `an_invented_tree_is_kept_at_three_places_and_read_back` |
| REQ-ENGINE-003 | A copy at a folder place is removed (bytes and record) only after a person's approval, with held, checked witnesses on two other devices, one at another site; without them the copy stays, and an approval left waiting is carried out once the witnesses are back. | `a_copy_is_removed_only_with_approval_and_proof` |
| REQ-ENGINE-004 | A damaged copy found by a routine check is moved aside, its bytes kept, and written again from a verified copy; a missing copy is written again. | `damaged_and_missing_copies_are_found_by_checks_and_repaired` |
| REQ-ENGINE-005 | The index file written when the engine closes equals the live index, and equals, byte for byte, the index rebuilt from the places' journals alone after the index file was deleted. | `the_index_rebuilt_from_the_files_equals_the_index_before` |
| REQ-ENGINE-006 | A reopened engine takes a new run number, replays the journals into the same index, does not write again an object offered again, and goes on accepting new ones. | `the_index_rebuilt_from_the_files_equals_the_index_before` |
| REQ-DRILL-001 | A drill takes its objects by a deterministic seeded sample (the lowest SHA-256 of seed and id, memory bounded by the sample) or by a chosen list; the same seed over the same archive gives the same objects in the same order. | `a_seeded_drill_proves_every_place_restorable_and_verifies_offline`; `the_same_seed_gives_the_same_sample_whatever_the_order` |
| REQ-DRILL-002 | Each object is restored from each place (the engine's places and any other given, sealed or external) into a scratch folder, its SHA-256 verified, and the scratch file removed; a place is "proved restorable" only when every drawn object came back whole from it. | `a_seeded_drill_proves_every_place_restorable_and_verifies_offline`; `damage_loss_and_an_unknown_object_are_typed_results_and_a_sealed_place_is_proved` |
| REQ-DRILL-003 | The drill record (selection, start and end, the journal's head, objects, places, one result per object and place, verdicts) is signed with ed25519 by a key from a host-given file and kept create-only at every place of the engine under `drills/`, beside the journal. | `a_seeded_drill_proves_every_place_restorable_and_verifies_offline` |
| REQ-DRILL-004 | Failures are typed results, never a stop: `Missing`, `Damaged`, or `Failed` with `Unreachable`, `Refused`, `Sealing`, `Io` or `Scratch`; such a place is `NotProved`. | `damage_loss_and_an_unknown_object_are_typed_results_and_a_sealed_place_is_proved` |
| REQ-DRILL-005 | `verify_drill` checks a record offline with nothing but its bytes and the public key: a changed byte is `BadSignature`, another key `WrongSigner`, verdicts that claim more than the results show `VerdictsDisagree`, other bytes `NotARecord` or `Malformed`. | `a_changed_or_falsely_signed_record_does_not_verify` |
| REQ-DRILL-006 | A rebuild drill (`Engine::rebuild_drill(places, empty_home, key)`) makes the index again from any places alone (a folder, a volume attached at another path, an object store) into an empty home, times the journal merge, the index build and the verification, compares the result with the live index's bytes, and keeps a signed record (phases, times, objects, bytes, the journal's head, matched or not) beside the journal; a home that is not empty is refused. | `a_rebuild_drill_makes_the_index_again_from_the_places_alone_into_an_empty_home` |
| REQ-ENGINE-008 | Every disagreement of the journals is listed for a person, in words: what kind, which record, the records around it, and every place's reading side by side with its moment and facts. A preview shows what a choice would do without writing. Resolving by a named choice carries it out in the journal files (every byte kept) and records who decided, why and when at every place; the engine then opens with the same index (or, after a new writer, takes the objects again). A wrong id or a choice that does not fit is a typed error naming what is allowed; the same decision twice does nothing again; a deferred conflict leaves the rest working under a new writer. | `two_places_edited_differently_are_listed_previewed_resolved_and_reopened`; `keeping_both_gives_the_other_readings_corrections_again`; `deferring_keeps_the_rest_working_until_decided`; `a_gap_is_resolved_from_an_old_disk_or_by_a_new_writer` |
| REQ-ENGINE-009 | The kinds of disagreement are a closed list; every stop of the core's merge maps to kinds without a wildcard; every kind has choices and a recommended one; random damage and edits at random places always end, after the recommended choices, in a clean merge with every guarantee. | `every_kind_has_a_way_forward_and_every_stop_has_kinds`; `random_damage_ends_in_a_clean_merge_after_the_recommended_choices` |
| REQ-ENGINE-010 | The same journals at the same places give the same conflicts, in the same order, with the same ids; the same resolution writes the same bytes. | `the_same_journals_give_the_same_conflicts_ids_and_bytes` |
| REQ-ENGINE-011 | The engine's index keeps its memory bounded whatever the archive's size: records wait in a table in memory up to a byte budget, then merge into a sorted run of pages on disk, read through a page cache with a byte budget; its canonical bytes, records and scan answers are the same whatever the budgets; at 100,000 and 1,000,000 objects its peak resident memory stays under 64 MB. | `a_paged_index_gives_the_same_bytes_records_and_scans_as_one_in_memory`; `the_index_of_100k_and_1m_objects_stays_under_64_mb` (ignored by default; run with `--ignored` on the build box) |
| REQ-ENGINE-012 | A page of the index torn or changed on disk is found by its hash when read and never trusted: a lookup reports it, never a wrong record, and no canonical bytes come from a torn index. | `a_torn_page_is_found_and_never_trusted` |
| REQ-ENGINE-013 | A place given its own old seal key (`seal_key`, a file outside the place) keeps every copy sealed (encryption at rest): its copies are verified and fetched through the seal as their plain bytes, the plain bytes never lie on its disk, new files are sealed with the home's data keys (REQ-ENGINE-020) and old ones still read with the place key; other places are not affected. | `a_sealed_place_keeps_only_sealed_bytes_and_its_copies_verify_and_read_back_plain` |
| REQ-ENGINE-014 | A sealed place must name the escrow bundle of its key (`seal_escrow`, outside the place): at opening, a place with no bundle named, or whose bundle is not there, is refused with `EngineError::Place` and `SealFault::EscrowMissing` (`escrow_missing`); a bundle of another key with `EscrowMismatch` (`escrow_mismatch`). The check reads the key id in clear and needs no passphrase. Places without `seal_key` are not affected. | `a_sealed_place_without_its_escrow_or_with_another_keys_is_refused_at_opening` |
| REQ-ENGINE-015 | The key ledger in the home folder (never at a place) records key events, each line numbered from 1, timed, closed by a checksum and flushed before the call returns: `created`, `escrowed` (with the bundle's SHA-256), `sealed` (key and place, once per pair, at opening), `retired`, `shredded`. A torn last line is left out and cut before the next append; a changed line before the end is refused. An archive with no sealed place never writes it. | `the_key_ledger_records_each_sealing_once_in_checksummed_lines`; `every_event_reads_back_and_a_changed_byte_is_seen` |
| REQ-ENGINE-016 | Crypto-shredding, first part: `shred_key` overwrites with zeros, flushes and removes the key file and the named escrow bundle (refusing, and destroying nothing, when the bundle holds another key), then records `shredded` in the key ledger; the place sealed with that key no longer opens. | `shredding_destroys_the_key_and_its_escrow_and_is_recorded` |
| REQ-ENGINE-017 | An S3-compatible place (`PlaceSpec::with_s3`, an `S3Spec` naming a loopback `http://` endpoint, a bucket, a prefix and the environment variables holding the keys) keeps its copies sealed in the bucket: they are verified and fetched through the seal as their plain bytes, no plain byte of a copy lies in the bucket, `Engine::place` has no folder for it, and the engine opens it again as the same place. | `a_sealed_s3_place_keeps_verified_sealed_copies_and_the_index_is_rebuilt_from_it` (with a store: `scripts/s3-test.sh`) |
| REQ-ENGINE-018 | The rebuild of the index, the governance book, the head anchor's view and the resolution of conflicts open sealed places, S3 places included, through their seals: the index rebuilt from every place, and from one sealed place alone (a sealed folder, or the S3 place), gives the bytes of the live index. | `the_index_is_rebuilt_through_the_seal_from_a_sealed_folder_place_alone`; `a_sealed_s3_place_keeps_verified_sealed_copies_and_the_index_is_rebuilt_from_it` |
| REQ-ENGINE-019 | An S3 place is refused with `EngineError::S3` and a typed `S3Refusal` before anything is sent: unsealed (neither the home's data keys, `with_tenant_keys`, nor an old `seal_key` with its `seal_escrow`: `s3_not_sealed`), as a removable volume, with `https://` (not built in: a TLS terminator on this host), with `http://` to another host (`s3_plain_http_off_host`), a user name in the endpoint, virtual-hosted style, a bad bucket, prefix or region, a variable name that is not `[A-Z_][A-Z0-9_]*`, or a key variable not set at opening (`s3_credential_missing`). | `an_s3_place_unsealed_off_host_or_without_its_keys_is_refused_before_anything_is_sent`; `endpoints_buckets_and_variable_names_are_checked_before_anything_is_sent` |
| REQ-ENGINE-020 | A place sealed with the home's data keys (`PlaceSpec::with_tenant_keys`, `sealed = true`) keeps each object's files (bytes, declaration, manifest, sidecar) sealed with that object's own data key, and the bookkeeping with one data key of its own; data keys live wrapped in the home (`data-keys/`), never at a place. The engine does not open while the archive's own KEK is missing (`tenant_key_missing`) or has no confirmed escrow (`escrow_missing`); a KEK file is mode 0600 on unix. The key ledger records `tenant-key-created`, `escrowed`, `rewrapped`, `retired`, `tenant-key-destroyed` and `data-key-destroyed`. | `objects_are_sealed_each_with_its_own_data_key_under_an_escrowed_tenant_key`; `every_event_reads_back_and_a_changed_byte_is_seen` |
| REQ-ENGINE-021 | An object's tenant is the value of its `tenant` label as the offer carries it, else the tenant its data key already has, else the archive's. An offer is refused while the tenant has no KEK (`tenant_key_missing`) or its escrow is not confirmed (`escrow_missing`), with a value that names no tenant (`tenant_invalid`); once the object's data key is made, a label naming another tenant is refused (`tenant_mismatch`). Every sealed place uses the same data key for an object. | `the_tenant_comes_from_the_tenant_label_and_its_escrow_gates_intake` |
| REQ-ENGINE-022 | Rotation: with a newer KEK made and escrowed, `rewrap_tenant` rewraps every data key of the tenant under it (through the `KeyWrapping` trait, never re-encrypting data), records `rewrapped` and `retired` for each older KEK, refuses a current KEK without escrow, leaves every file at every place unchanged, and does nothing when run again; copies still verify. | `retiring_a_tenant_key_rewraps_its_data_keys_and_touches_no_copy` |
| REQ-ENGINE-023 | Crypto-shredding: `shred_object_key` destroys an object's data key and `shred_tenant_keys` every KEK of a tenant and the escrow bundles named (each must hold one of its KEKs), refused while the archive still holds the object or any of the tenant's (`object_still_held`) and for the archive's own KEK (`archive_key_kept`); each destruction is recorded in the key ledger, and a copy left at a place out of reach no longer opens (`key_destroyed`). An object's data key is also taken off every key shelf in reach; each shelf out of reach is recorded (`key-copy-left`), and a reshelving takes the copy off once the place is back. | `shredding_an_objects_key_reaches_a_copy_out_of_reach_and_the_certificate_names_it`; `shredding_a_tenants_keys_destroys_them_and_their_escrow_and_the_certificate_names_it` |
| REQ-ENGINE-024 | A removal certificate issued after a key's destruction names it (`keys_destroyed`: the data key or the tenant KEK, its id and moment, and `KeyCopyLeft` for each place whose shelf kept a copy), so the copies it lists as left are left with their keys destroyed; it still verifies. A certificate without destroyed keys keeps the bytes it had before they existed. | `shredding_an_objects_key_reaches_a_copy_out_of_reach_and_the_certificate_names_it`; `shredding_a_tenants_keys_destroys_them_and_their_escrow_and_the_certificate_names_it`; `destroyed_keys_read_back_and_a_certificate_without_them_keeps_its_bytes` |
| REQ-ENGINE-025 | Every data key is also shelved, wrapped under its tenant's KEK with its description sealed under the data key, at each attached place that is not a removable volume (`keys/<id>/<kek>`, create-only, by the place's safe write); `Engine::reshelve` writes every key under its current KEK and takes off older items. With the home lost entirely, `recover_tenant` with one KEK's escrow bundle and any one surviving place writes the KEK, its ledger lines and the tenant's data keys again (never a destroyed one; safe to run again), and the engine opens and reads every sealed copy back byte for byte. | `the_data_keys_are_recovered_from_one_place_and_the_kek_escrow_alone`; `retiring_a_tenant_key_rewraps_its_data_keys_and_touches_no_copy`; `an_item_reads_back_and_its_description_opens_only_with_its_key` |
| REQ-ENGINE-026 | When a place comes back (`Engine::attach`, at opening too), every destroyed data key the ledger says was left on its shelf is taken off before the place is attached and serves any read, and `key-copy-removed` is recorded; when that fails the place is not attached. A certificate issued afterwards names the copy as left at the place and removed when it came back (`KeyCopyRemoved`). | `a_returning_place_loses_the_destroyed_key_before_it_serves_a_read` |
| REQ-ENGINE-027 | The ledger keeps a durable record of every place that ever held a key shelf (`places-tracked`, then `shelf-place` once per place), and the home the places of every sealed copy written. Shredding an object's key records each place no longer configured that held a shelf or a sealed copy, and the certificate names it (`KeyCopyMayBeLeft`: "key copy may be left at <place>, no longer configured"; `CopyMayBeLeft`: "copy may be left at <place>, no longer configured"); a data key made before places were tracked gets `ConfiguredPlacesOnly` ("covers configured places only"). | `a_place_no_longer_configured_is_named_as_maybe_keeping_a_copy`; `a_key_made_before_places_were_tracked_covers_configured_places_only` |
| REQ-ENGINE-007 | The rebuild of the index of 100,000 adopted objects from the places' files gives the same bytes as the index before; its peak resident memory and time are measured in a child process. | `rebuild_100k_files_from_the_files` (ignored by default; run with `--ignored` on the build box) |

## Corrections (smriti-core, smriti-engine)

Tests are in `crates/smriti-engine/tests/corrections.rs`; corrections are also in the
simulator's mix (`crates/smriti-core/tests/simulation.rs`).

| Id | Requirement | Tests |
|---|---|---|
| REQ-CORR-001 | A correction says that object B supersedes object A; the link is kept both ways: A's record names B (`superseded_by`), B's record names A (`supersedes`). | `a_correction_retires_links_both_ways_and_keeps_every_copy` |
| REQ-CORR-002 | A retired object is only hidden from views: every copy stays, recorded as before, with its bytes at every place; the correction gives no wish and removes nothing. | `a_correction_retires_links_both_ways_and_keeps_every_copy` |
| REQ-CORR-003 | A correction is one journal fact with who decided and why; it holds after the index is rebuilt from the files and after a reopen. | `a_correction_retires_links_both_ways_and_keeps_every_copy`; `the_journal_record_names_who_and_why` |
| REQ-CORR-004 | Corrections the index does not allow (an unknown object, a retired object again, a retired successor, a full successor) are refused by the engine with a typed `CorrectionRefusal`; corrections over their own limits (the same object, nobody named, no reason, too long) are refused by the core with `Refused::Correction`. | `corrections_the_index_or_the_core_does_not_allow_are_refused_typed` |
| REQ-CORR-005 | Corrections in the seeded simulator's mix keep every guarantee, and every link is kept both ways. | `seeded_worlds_keep_every_guarantee` |
| REQ-CORR-006 | A person revokes the correction that stands (`Engine::revoke_correction`, one journal fact, tag 31, with who and why): the retired object is current again, the successor forgets it, and a new correction of it may be made; a revocation naming another correction is refused (`CorrectionRefusal::NotStanding`); the live and rebuilt indexes stay equal and a restart keeps the links. | `a_revoked_correction_makes_the_object_current_and_lets_it_be_corrected_anew` |

## The anchored journal head (smriti-engine)

Tests are in `crates/smriti-engine/tests/head_anchor.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-HEAD-001 | An anchored engine writes the newest record's number, writer and hash to a head file at a path the host chose, outside the places, after every commit (replaced whole); a journal whose newest record is the anchored one opens. | `the_head_follows_every_commit_and_a_matching_journal_opens` |
| REQ-HEAD-002 | Before anything is written, a journal that ends before the anchored record, lacks it below newer records, or exists without a readable head file is refused with a typed `HeadSituation`. | `a_journal_behind_the_head_is_refused_and_a_person_chooses`; `a_missing_anchored_record_below_newer_ones_is_refused`; `a_missing_or_unreadable_head_with_a_journal_is_refused` |
| REQ-HEAD-003 | A record of the anchored number and writer with another hash (another chain under the same names) is refused as `DifferentChain`. | `another_chain_under_the_same_names_is_refused` |
| REQ-HEAD-004 | A journal that holds the anchored record and newer ones (a crash between a commit and the head's write) opens, and the head catches up. | `a_journal_ahead_of_the_head_opens_and_the_head_catches_up` |
| REQ-HEAD-005 | Each situation has a closed list of choices; a choice outside it is refused, a choice about a situation the files no longer show is refused, `AcceptJournal` re-anchors the head at the journal's newest record, and the others change nothing. | `a_journal_behind_the_head_is_refused_and_a_person_chooses` |

## Views and the share lock (smriti-views)

Tests are in `crates/smriti-views/tests/views.rs`, `lock.rs`, `reflink_views.rs` (ignored; run
with `SMRITI_REFLINK_DIR` on a reflink file system) and `share_two_sided.rs` (ignored; run with a
Samba folder and its CIFS mount).

| Id | Requirement | Tests |
|---|---|---|
| REQ-VIEW-001 | A view is a folder tree of the current objects verified at one place, each at the path its naming rule gives (by default the first original name). | `the_view_shows_current_objects_by_name_and_hides_retired_and_withdrawn` |
| REQ-VIEW-002 | Objects retired by a correction and withdrawn objects are never shown; they are counted in the report. | `the_view_shows_current_objects_by_name_and_hides_retired_and_withdrawn`; `a_view_of_reflinks_hides_the_retired_and_never_changes_the_original` |
| REQ-VIEW-003 | Copies at the place that the journal does not account for (their accept or correction record missing) are counted and reported with examples, never shown. | `copies_the_journal_does_not_account_for_are_counted_and_never_shown` |
| REQ-VIEW-004 | A reflink the file system refuses stops the build with a typed `ReflinkRefused` (object, reason, system code); nothing is copied, the new tree is removed, nothing is switched. | `a_refused_reflink_stops_typed_and_nothing_is_copied` |
| REQ-VIEW-005 | A full copy stands in for a refused reflink only when a person allowed copying (`CopyAllowed`), only for refusals of the file system itself, and is counted apart from clones. | `the_view_shows_current_objects_by_name_and_hides_retired_and_withdrawn` |
| REQ-VIEW-006 | A place with no journal record but any sign of one (the head file, a journal folder, object folders, objects in the index) stops with `JournalMissing` and the signs; a place with no sign gives an empty view. | `a_place_with_signs_of_a_journal_but_no_record_stops_journal_missing` |
| REQ-VIEW-007 | Names are safe (relative, no empty, `.` or `..` part, no control character, bounded) and unique (a taken name gets the id as a suffix; an unusable one lies under `_unnamed/` by id); labels name folders by the rule's keys. | `unsafe_and_taken_names_are_made_safe_and_unique`; `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` |
| REQ-VIEW-008 | A rebuild fills a new tree and switches it in by renaming a link over `current`; on any error the new tree is removed and `current` is unchanged; after a switch the old tree is removed. | `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` |
| REQ-VIEW-009 | On a file system that shares extents, every object shown is a reflink (no copy), and changing a file in the view leaves the original unchanged. | `a_view_of_reflinks_hides_the_retired_and_never_changes_the_original` |
| REQ-LOCK-001 | The lock is created with a no-replace create, holding host, run, renewal count and the holder's moment; another holder gets `HeldByOther { host, age }`; the same run finds it its own; owner names are one plain word. | `the_lock_is_created_once_and_names_its_holder` |
| REQ-LOCK-002 | The lock is renewed on its period (default 10 s); a local clock that went back renews at once. | `renewal_rewrites_the_lock_on_its_period` |
| REQ-LOCK-003 | A lock not renewed for `stale_after` (default 60 s) is taken over (`TakenOverStale { previous }`), including one torn by a power cut; the holder it was taken from finds it lost. | `a_lock_left_by_a_power_cut_is_taken_over_when_stale`; `engines_racing_to_take_over_a_stale_lock_never_both_win` |
| REQ-LOCK-004 | Engines racing for a free lock, or to take over a stale one, never both win. | `two_engines_racing_for_a_free_lock_never_both_hold_it`; `engines_racing_to_take_over_a_stale_lock_never_both_win` |
| REQ-LOCK-005 | Staleness is judged by the share's clock alone (the lock file's modification time against a probe file's on the same share): hosts whose clocks are hours apart neither take over a fresh lock nor fail to take over a stale one. | `clocks_of_hosts_hours_apart_never_decide_staleness` |
| REQ-LOCK-006 | The lock is confirmed (ours, not stale by the share's clock, renewed) before every switch of a view; a lock never taken, lost or gone stale is refused with a typed error and nothing is switched. | `a_lock_gone_stale_or_lost_is_refused_at_confirmation`; `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` |
| REQ-LOCK-007 | On one Samba folder used from its own disk and through a CIFS mount (vers=3.0) at once, two holders at once means exactly one wins, and a killed holder is taken over from either side while a live one renewing is not. | `two_holders_from_both_sides_at_once_exactly_one_wins`; `a_killed_holder_is_taken_over_from_either_side` |
| REQ-PLACEATTR-001 | A place spec's medium and offline mark are declared at opening when the journal does not have them yet, a group of disks is declared through the engine, and the engine gives the 3-2-1 picture of each object and of the archive; the index rebuilt from the files gives the same media, groups and picture. | `the_engine_declares_media_and_groups_and_gives_the_three_two_one_picture` (`tests/status.rs`) |

## Process control (smriti-control)

Tests are the unit tests of `crates/smriti-control/src` and the files
`crates/smriti-control/tests/control.rs` and `restart.rs`. Every test runs on a manual clock:
the controller reads no clock, every call brings the engine's moment.

| Id | Requirement | Tests |
|---|---|---|
| REQ-CONTROL-001 | A job (adopt, fetch-back, repair sweep, sync, check sweep) has an id, progress (items done, failed and in all; bytes done and in all) and an ETA from the rate measured over the time it ran; time paused by a person does not count; a paused job shows its ETA stopped and an ended job shows it over. | `the_eta_follows_the_measured_rate`; `a_pause_stops_new_tickets_and_resume_continues_where_it_stood` |
| REQ-CONTROL-002 | A pause of a job, a class or everything keeps every ticket of it from starting; a ticket already running finishes and counts; resume continues from where it stood; with only paused work queued the controller waits for a command, never for a moment. | `a_pause_stops_new_tickets_and_resume_continues_where_it_stood`; `a_restart_keeps_pauses_and_a_host_recount_raises_progress` |
| REQ-CONTROL-003 | Cancel hands the job's queued tickets back to the host, lets no ticket of it start again and refuses new ones; running tickets finish and count; the job is cancelled once none runs; nothing is left half done (guarantee 9). | `cancel_hands_back_queued_tickets_and_lets_running_ones_finish`; `cancel_mid_job_then_a_power_cut_leaves_a_consistent_state` |
| REQ-CONTROL-004 | Each class shows its wait bound: turns (`ceil(slots / share) × cycle length`), and with a cap the most a turn waits for it and the bound in milliseconds; the longest wait seen; and why the class is held now, if it is. | `the_starvation_bound_holds_with_the_cap_on` |
| REQ-CONTROL-005 | The classes map onto the core's scheduler classes in order (new work, a person's request, repair, routine check), with sync last; one cycle of shares serves them, a share of 0 is refused, and under a stream of new work with the cap on no ticket waits longer than its class's bound (guarantee 8). | `classes_map_onto_the_core_classes_in_order`; `the_cycle_interleaves_five_classes_by_their_shares`; `the_starvation_bound_holds_with_the_cap_on`; `refusals_are_typed_and_change_nothing` |
| REQ-CONTROL-006 | The bandwidth cap is a token bucket on the engine's clock: by any moment `t`, no more than `max(burst, largest ticket) + rate × t` bytes have started; over a long run the rate is within 5 % of the cap; a ticket larger than the burst starts from a full bucket; a place's cap slows only that place. | `the_bucket_refills_at_its_rate_and_lets_large_tickets_through_from_full`; `the_bandwidth_cap_holds_within_five_percent`; `a_place_cap_slows_only_that_place` |
| REQ-CONTROL-007 | Time windows per class or per place, in local time by an offset the host states, open and close at their minutes, also over midnight; a held ticket starts at the first moment its window opens, and the controller says when that is. | `a_window_over_midnight_opens_and_closes_in_local_time`; `windows_open_and_close_in_local_time` |
| REQ-CONTROL-008 | A health gate is a probe the host supplies, asked at a stated interval; while it fails it holds only the classes it names, with a typed reason shown; the controller asks again at the interval and the classes go on once it is sound. | `a_failing_gate_holds_only_its_classes` |
| REQ-CONTROL-009 | Every control decision is a numbered record of one text line closed by a checksum; every record reads back to itself, and a torn line does not read. | `every_record_reads_back_and_a_torn_line_is_seen` |
| REQ-CONTROL-010 | The controller is rebuilt from its log alone after a power cut: jobs, their states and last checkpoints, and pauses come back; a cancel cut short is completed and recorded; a torn last line is cut off; a damaged line before the last, or a gap in the numbers, stops the opening with a typed error; a host's recount from its index raises progress, never lowers it. | `cancel_mid_job_then_a_power_cut_leaves_a_consistent_state`; `a_restart_keeps_pauses_and_a_host_recount_raises_progress`; `damage_or_a_gap_in_the_log_stops_the_opening` |
| REQ-CONTROL-011 | Every refusal is typed and changes nothing: an unknown job, a job that is over, a full job table, a ticket larger than the largest, a ticket given twice, a full queue, the end of a ticket that is not running, a setting that does not fit. | `refusals_are_typed_and_change_nothing` |

## Place telemetry (smriti-control)

Tests are the unit tests of `crates/smriti-control/src/telemetry` and
`crates/smriti-control/tests/telemetry.rs`, on a manual clock.

| Id | Requirement | Tests |
|---|---|---|
| REQ-TELEMETRY-001 | The space of a place (total, free, available; used = total − free) is read by a probe: a folder place reads its file system (statvfs on unix, GetDiskFreeSpaceExW on windows, through `fs4`, no unsafe code); any other place brings its own probe. A missing folder, a refusal, an unreachable place and numbers that do not fit together are typed errors. | `a_folder_tells_its_space_and_a_missing_one_a_typed_error`; `the_last_error_of_a_place_is_typed_and_counted` |
| REQ-TELEMETRY-002 | Growth per day is a straight line fitted by least squares, in integers, to the used bytes of the samples inside a stated window back from the present; the forecast "full in N days" is the available space over that growth, rounded down, given with the growth and its window; a place that does not grow is not forecast to fill; too few samples or no reading give a typed "no forecast". | `a_steady_growth_is_fitted_and_forecast_with_its_window`; `steady_growth_gives_a_full_in_forecast_with_its_window` |
| REQ-TELEMETRY-003 | Samples are kept in a bounded ring per place, at most one per stated spacing, the oldest dropped first; the latest reading is always shown; the table of places is bounded and refuses a place beyond it with a typed error. | `the_ring_and_the_place_table_are_bounded` |
| REQ-TELEMETRY-004 | The last error of each place is kept, typed (a space reading or a wish failure the engine reports), with when it came and how many failures in a row led to it; a good reading ends the run and keeps the last error shown. | `the_last_error_of_a_place_is_typed_and_counted` |

## Run-time settings and alerts (smriti-control)

Tests are the unit tests of `crates/smriti-control/src/settings.rs` and
`crates/smriti-control/tests/alerts.rs`, on a manual clock.

| Id | Requirement | Tests |
|---|---|---|
| REQ-SETTING-001 | Every threshold, budget, cap, window, share and interval of the controller and its alerts is a named setting with a documented default inside a validated range; every name and default reads back from its text. | `every_setting_has_a_name_a_default_in_range_and_reads_back` |
| REQ-SETTING-002 | A setting changes at run time by a command with who and why; it is checked first (out of range, wrong kind, a clear threshold beyond its raise, the burst of a cap that is off, settings that do not fit together are typed refusals that change nothing) and takes effect at the next call: a narrowed window holds the queued tickets of a running job at once, a lowered alert threshold raises at once. | `a_window_and_a_threshold_changed_mid_run_take_effect_and_replay` |
| REQ-SETTING-003 | A setting change is a record of the control log with its moment, who and why; the controller rebuilt from the log has the same settings and the same effect. | `a_window_and_a_threshold_changed_mid_run_take_effect_and_replay` |
| REQ-ALERT-001 | Alerts are typed events of a closed set of kinds (a copy waiting, a place away, checks overdue, objects below target, a place filling, a place full soon, repeated errors, intake refused for space), each raised once when its level passes the raise threshold and cleared once after the level stayed calm for the quiet time; the open alerts can be listed. | `archive_alerts_raise_once_and_clear_once_after_the_quiet_time` |
| REQ-ALERT-002 | Hysteresis: a level that wavers between the clear and the raise thresholds, or drops below the clear threshold for less than the quiet time, raises once and clears once. | `a_level_wavering_near_the_threshold_does_not_flap` |
| REQ-ALERT-003 | Place alerts take their levels from the telemetry (used share, the full-in forecast, errors within the stated window) and the time away the host states. | `place_alerts_come_from_the_telemetry_and_the_time_away` |
| REQ-ALERT-004 | A host-supplied sink hears every event, in order, as the event buffer has it; the default sink keeps nothing. | `a_sink_hears_every_event_in_order` |

| REQ-LABEL-003 | Through the engine, labels are set at the offer and changed later; a change the fold would skip is refused with its typed problem; the labels are rebuilt from the files with the index, and `label_history` reads every change back from the journals, in order. | `labels_are_kept_and_queries_group_and_simulate_by_them` (`tests/queries.rs`) |
| REQ-QUERY-001 | `status_by_label` gives counts and bytes by value of a key (objects without it first) and protection (protected, below target, at risk, lost), in that order; it keeps at most `groups_max` groups and fails with `TooManyGroups` beyond; the same index gives the same rows. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-002 | `lost_if` gives, in id order, the objects that would keep fewer valid copies than a bound if every place under a site, device or volume were lost (a disk of a group stands for its whole device); an undeclared node is `UnknownNode`. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-003 | `below_target` gives, in id order, the objects below their target, optionally only those with one label value; `oldest_check_by_label` gives, for each value, the verified copy checked longest ago. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-004 | Every query reads one record at a time and gives its rows to a visitor that can stop it; a key that is not valid is a typed error. | `labels_are_kept_and_queries_group_and_simulate_by_them` |

## The program (smriti-cli)

Tests are in `crates/smriti-cli/tests/cli.rs`, which runs the `smriti` binary as a person
would, on invented trees in fresh folders, and in the unit tests of `crates/smriti-cli/src`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-CLI-001 | One TOML file names the home folder, the engine's UUID, the adopted tree's manifests, the core's settings and the places (root, UUID, site, device and volume names, can hold, offline only, check age). `smriti init` writes a commented example with new UUIDs and never writes over a file; `smriti verify` reads it, checks the settings with the core's own check and refuses a place name or UUID given twice, a device at two sites or a volume on two devices. Names become domain nodes by a hash, the same in every run. | `init_writes_a_config_that_verifies_and_bad_input_gets_plain_codes`, `ids_read_back_as_they_are_written` |
| REQ-CLI-002 | Exit codes are plain and documented: 0 done, 1 configuration, 2 usage, 3 removal refused for now, 4 problems found, 5 index differs, and one code for each error class (REQ-CLI-010); an unknown command or option, or a missing argument, is a usage error with one line on standard error. | `the_command_line_is_read_plainly`, `init_writes_a_config_that_verifies_and_bad_input_gets_plain_codes` |
| REQ-CLI-003 | `smriti adopt <tree>` keeps every data file of an existing tree at the places, through the engine, and says how many files were offered, held back and not objects. | `adopt_then_status_check_a_refused_remove_and_a_matching_rebuild` |
| REQ-CLI-004 | `smriti status` reads the index from the places' journals without writing anything and shows objects and bytes, copies by state, the places, verified copies by site and by device, objects below the copies target, the copy checked longest ago and the core's loss-risk number; `--json` gives the same for scripts. | `adopt_then_status_check_a_refused_remove_and_a_matching_rebuild`, `added_files_are_kept_shown_by_path_and_checked_with_all` |
| REQ-CLI-005 | `smriti check` opens the engine, runs due checks and repairs until idle, writes the index file, and exits 4 when damaged or missing copies or objects below the target remain; `--json` gives the report. | `adopt_then_status_check_a_refused_remove_and_a_matching_rebuild` |
| REQ-CLI-006 | `smriti remove <id> --place <name> --approve` records a person's approval and nothing more: the engine's proof rule decides. Without witnesses on enough other devices and sites the copy stays, the program exits 3 and says the approval waits; with them the copy is removed; without `--approve` nothing is recorded. | `adopt_then_status_check_a_refused_remove_and_a_matching_rebuild`, `a_remove_with_proof_is_carried_out_and_one_without_approve_is_refused` |
| REQ-CLI-007 | `smriti rebuild-index` rebuilds the index from every place's files, writes nothing, and compares it byte for byte with the live index file: 0 when they are the same, 5 when they differ or there is none. | `adopt_then_status_check_a_refused_remove_and_a_matching_rebuild` |
| REQ-CLI-008 | `smriti add <file>...` keeps the files and names each with its SHA-256; `smriti show` takes that id or the file itself and shows the record and its copies; `smriti check --all` reads every copy once in one run. | `added_files_are_kept_shown_by_path_and_checked_with_all` |
| REQ-CLI-009 | `smriti run` is the daemon: it holds the home lock, runs until idle, sleeps until the next deadline (between 20 ms and 60 s), and on SIGTERM or Ctrl-C closes the engine cleanly, writes the index file, lets the lock go and exits 0. | `the_daemon_starts_and_stops_cleanly_on_sigterm` (unix only), `the_daemon_sleeps_to_the_next_deadline_within_bounds` |
| REQ-CLI-010 | Every error is typed: each engine error falls in one class by an exhaustive match (settings 6, place 7, storage 8, journals disagree 9, internal 10), and a held home folder is 11; each class has its own stable exit code and one plain message that says what to do next. Nothing panics. | `every_engine_error_has_a_stable_class_and_code`, `each_error_class_exits_with_its_own_code` |
| REQ-CLI-011 | `smriti conflicts` lists the journal conflicts sorted by id, each with its kind, whether it stops the archive from opening, and the recommended choice as the exact command (`--json` for scripts); `smriti conflicts show <id>` puts the readings side by side and gives every allowed choice with what it does and its command; `smriti resolve <id> --keep <place> \| --both \| --new-writer \| --defer \| --restore-from <folder> --by <name> [--note] [--at <ms>] [--preview]` previews or carries out one choice through the engine. A choice the kind does not allow exits 12 with the allowed ones as commands; an unknown id 13; each other resolve error has its own code (14 to 17, usage, storage, internal). Resolving the same way again does nothing and says so. | `the_command_line_is_read_plainly`, `a_gap_is_listed_shown_refused_a_wrong_choice_and_restored_from_an_old_disk` |
| REQ-CLI-012 | The same archive gives the same output bytes: lists are in the configuration's order or sorted by name, and no wall-clock reading is printed (times shown are the records' own). | `the_same_archive_gives_the_same_output_bytes` |
| REQ-CLI-013 | The home lock records `host=<name> pid=<number>`. A lock that names this host and a process not running here (known on Linux, through `/proc`) is taken over, and the program says so on standard error; a lock of a running process, of another host, or that names no process stays, and the program exits 11 naming the file to remove by hand. | `a_lock_names_its_host_and_process`, `a_lock_left_by_a_dead_process_of_this_host_is_taken_over` |
| REQ-CLI-014 | The program answers to `smriti` and to its short name `smr`, and reads its command line as established tools do: `-h`/`--help` on every command and `help <command>`, `-V`/`--version`, a suggestion for a mistyped command, `--` to end the options, colour only on a terminal and never with `NO_COLOR` (`--color auto|always|never`), usage errors on standard error with exit code 2, help and version on standard output with 0, the exit codes listed in the help, and `completions <shell>` for bash, zsh, fish, elvish and PowerShell. | `the_short_name_help_version_and_completions_behave_as_established_tools_do` |
| REQ-CLI-015 | With an `[api]` table (socket or loopback port, token file, offer and fetch roots, paths read from the file's folder), `smriti run` serves the control API of docs/control-api.md under the home lock, its worker carrying out the archive's work, and stops cleanly on SIGTERM, letting the lock go. | `with_an_api_table_the_daemon_serves_the_control_api` |
| REQ-CLI-016 | `smriti adopt` onto places with no room left ends with exit code 4 (problems), naming each place where writes were given up; after space is freed, a second run finishes the rest with exit code 0. | `an_adopt_onto_full_places_exits_with_problems_names_the_place_and_a_second_run_finishes` |
| REQ-CLI-017 | `smriti seal-key new <file>` makes a key file (never over a file) and records it in the key ledger; `seal-key escrow <keyfile> <bundle>` writes its escrow bundle and records it; `seal-key restore <bundle> <keyfile>` writes the key file again; `seal-key check <keyfile> <bundle>` proves both hold the same key and writes nothing; `seal-key ledger [--json]` shows the ledger. The passphrase comes from the variable named by `--passphrase-env`, else one line of standard input, never from the command line, and is never printed. A refused key or bundle exits 22. | `a_key_is_made_escrowed_restored_checked_and_its_events_are_in_the_ledger` |
| REQ-CLI-018 | A `[[place]]` with `kind = "s3"` and a `[place.s3]` table (`endpoint`, `bucket`, `prefix`, `region`, `access_key_env`, `secret_key_env`, `path_style`; keys named by environment variable only) is checked at load by the engine's S3 rules: unsealed, `https://`, plain HTTP to another host, a value where a variable's name belongs, `s3` without the table or the table without `s3` are refused with exit 1; a sealed S3 place on a loopback endpoint verifies, with no folder note for it. | `an_s3_place_is_refused_at_load_unless_sealed_local_and_named_by_variables` |
| REQ-CLI-019 | `smriti seal-key tenant new <name>` makes a tenant's KEK; `tenant escrow <name> <bundle>` writes its bundle, opens it again and records the escrow; `tenant rewrap <name>` rewraps the tenant's data keys under its newest escrowed KEK and retires the older ones (refused, exit 22, before the escrow); `tenant list` shows each KEK as current, escrowed, retired or destroyed; `rewrap` also reshelves; `seal-key recover <tenant> <bundle>` rebuilds the home's data keys from the shelves (exit 0, and the copies check); `seal-key shelve` reshelves. `[[place]] sealed = true` seals a place with the home's data keys. `seal-key shred --object <id> \| --tenant <name> [--escrow <bundle>]...` destroys nothing without `--approve` (exit 2), and is refused with exit 22 while the object is held or for the archive's own key. | `tenant_keys_are_made_escrowed_rewrapped_and_shredding_needs_approval`; `a_key_is_made_escrowed_restored_checked_and_its_events_are_in_the_ledger` |

## Governance: placement policy, holds, retention, removal flows (S4–S6)

Pure parts are tested in `crates/smriti-core/tests/guarantees/governance_rules.rs`; the engine
parts on real folder places in `crates/smriti-engine/tests/governance.rs`; the simulator runs
named holds and removals at the end of retention in its mix. See [governance.md](governance.md).

| Id | Requirement |
|---|---|
| REQ-GOV-001 | The placement policy (ordered rules, each a label selector and a target), the media of places and every named hold are journaled facts; the governance book is rebuilt from the places' journals alone, byte for byte. |
| REQ-GOV-002 | A dry run of any command set returns the facts it would journal, the objects and bytes it touches, the copies it would remove, the bytes it would free, the objects it would remove everywhere, every object left out with a reason from one closed list, and the 3-2-1 picture before and after. |
| REQ-GOV-003 | A dry run has no effect: the files of every place and of the engine's folder, the index bytes, the governance book and the journal's head are unchanged; the real run of the same set then does what the dry run reported. |
| REQ-GOV-004 | A named hold, set by a person with a reason, on one object or on every object a selector matches, refuses the authorization of any removal or leaving of the objects it covers until it is released; a hold released twice, or set twice, is refused. |
| REQ-GOV-005 | A removal wish for an object a named hold covers is refused at the last moment (by the core for holds on the object, by the engine for holds by selector), whatever approved the removal. |
| REQ-GOV-006 | Approvers are counted once each: a removal needs the policy's `approvers_min` distinct approvers, and the distinct approvers are recorded, sorted, in the authorization and the certificate. |
| REQ-GOV-007 | A removal is refused while any copy of the object lies at a place that is not reachable, unless a person's decision (who, why) is given; the copies then left are recorded with the reason `Unreachable`. |
| REQ-GOV-008 | A place is left only from its rule's moment on, with the copy there reachable, fresh verified copies on at least the rule's number (never fewer than guarantee 5's floor) of distinct other devices, the floor's copies at other sites, one copy at an offline-only place, and every matching rule's target still met without the copy; an offline-only place is never left automatically. |
| REQ-GOV-009 | A protective rule wins: no object it matches is removed or leaves a place, and a protective rule may not leave a place. |
| REQ-GOV-010 | A removal at the end of retention removes every copy at a reachable place that is not offline-only, without witnesses; copies at offline-only places are left and recorded with the reason `OfflineOnly`. |
| REQ-GOV-011 | A certificate (object, size, cause, places removed, copies left, bytes freed, approvers, a person's decision if any, the times, the journal's head) is made only once every authorized place's copy is removed, signed with ed25519 by the host's key, journaled, kept in the object's record, and issued once. |
| REQ-GOV-012 | A certificate verifies offline from its bytes alone; an edit of any field or of any byte fails verification, and a key other than the trusted one is reported. The same removal signed by the same key gives the same bytes. |
| REQ-GOV-013 | The certificate key file is refused when it lies inside a place's folder. |
| REQ-GOV-014 | An object's retention end is set by a person's command, or by the first matching rule (for an object without one) when the policy is applied. |
| REQ-GOV-015 | The due list holds the objects whose retention ended and that still have a copy, in order of the end, then of the object id, each with whether a hold covers it and whether a removal is authorized. |
| REQ-GOV-016 | A selector is an AND of terms `key = value` and `key exists`; one with no terms matches every object; keys and values out of their limits are refused. |
| REQ-GOV-017 | The copies an object wants per level and medium, and its offline and off-site copies, are the most any matching rule wants; the first matching rule gives the retention and the place to leave; the first matching protective rule is found; a policy out of its limits is refused. |
| REQ-GOV-018 | Governance facts have one canonical encoding and read back as written; a fact whose lists are out of order, repeated or over their limits is refused at the door. |
| REQ-GOV-019 | With named holds and removals at the end of retention in the simulator's mix, no removal wish is ever given out for an object a named hold covers, as the core knew it. |
| REQ-GOV-020 | With governance in the simulator's mix, every guarantee still holds after every step, and the index (with each object's governance) rebuilds from the files byte for byte. |
| REQ-GOV-021 | The setting `allow_unreachable_override` starts false; while it is false a removal that asks to go on without unreachable copies is refused (`GovernError::OverrideNotAllowed`), in a dry run too. Changing it is a journaled decision (who, why), shown by `GovernanceBook::allow_unreachable_override`, and the journal replays to the same setting. |
| REQ-GOV-022 | Every governance limit and threshold is a named setting (`governance.holds_max`, `governance.approvers_max`, `governance.rules_max`, `governance.picture_copies_min`, `governance.picture_media_min`, `governance.picture_off_site_min`, `governance.allow_unreachable_override`) with a documented default and range; a change is a journaled decision (who, why, when) that takes effect at the next step, a value out of range is a typed refusal, and the journal replays to the same settings. |
| REQ-GOV-023 | An authorized removal first waits in a holding area for the setting `governance.purge_wait_ms` (default 30 days, live-changeable): its copies stay on disk, out of every count and view (`removal_view_state` gives `HeldForPurge`), and a person may cancel it (journaled), restoring them; once the wait ends, `PurgeDue` begins the purge only if its proof holds again, and the certificate names the approval and purge times. |
| REQ-GOV-024 | At the purge, guarantee 5's witnesses are held and checked afresh by the core: witnesses damaged during the holding wait are found damaged at that check and recorded so, the copy being left is not removed, and the removal waits saying why (`too few checked copies on other devices`); the damaged witnesses are repaired once the removal's own holds on them have run out. |
| REQ-GOV-025 | A hold set while an authorized removal waits in the holding area stops its purge: at the end of the wait the purge is left out (`held`) and the copy stays. |
## Acceptance against the daemon (smriti-cli)

The suite in `crates/smriti-cli/tests/acceptance.rs` runs the `smriti` program as the daemon
that serves the control API, on invented files, as an operator's acceptance asks. The numbers
are the operator's proof numbers; proofs not listed here are not in the suite yet.

| Id | Requirement | Tests |
|---|---|---|
| REQ-ACCEPT-001 | P1: objects offered while the daemon is killed with SIGKILL at random moments: every object that got a receipt is found after the restart with a whole copy, the check after finds nothing wrong, and the index rebuilt from the files equals the live one. | `p1_every_receipt_survives_hard_kills_during_intake` |
| REQ-ACCEPT-002 | P2: an object offered with the sender's own digest is kept with it (a wrong digest is refused), a derived object names its origin, and both come back byte for byte. | `p2_the_original_and_a_derived_object_are_both_kept` |
| REQ-ACCEPT-003 | P3: two places on disks declared, through the API, as one striped device count once: three copies become two valid ones, and a removal whose only other witnesses lie on that one device is not carried out. | `p3_disks_of_one_striped_device_count_once` |
| REQ-ACCEPT-004 | P4: a copy deleted by hand is noticed by the check and written again from a good copy in the same check; the object is whole again. | `p4_a_copy_deleted_by_hand_is_noticed_and_written_again` |
| REQ-ACCEPT-005 | P5: a damaged copy is repaired from a good one, and then the other way round. | `p5_p9_damage_is_found_set_aside_and_repaired_both_ways` |
| REQ-ACCEPT-006 | P6: a blank disk is written only after a person labels it as a volume; copies reach it; its custody (location, custodian, taken out, brought back) is recorded and read with its history; detached, it shows attached false and checked out true apart, and a removal of its copy is not prepared while it is unplugged; after the working place is wiped, the volume attached again is recognised and every object is whole again. | `p6_a_volume_is_labelled_carried_away_and_brought_back` |
| REQ-ACCEPT-007 | P7: a hard kill in the middle of a fetch, a check with repairs, and a removal: after the restart the fetch goes on and every file comes out whole, the check run again repairs everything, the removal is done or still waiting with every other copy whole, and the index rebuilt from the files equals the live one. (Adopt, copy to a volume and view build are not in this proof yet.) | `p7_a_hard_kill_in_every_kind_of_job_leaves_nothing_half_done` |
| REQ-ACCEPT-008 | P8: with the home folder (index, run counter) deleted, the places alone give back every record, field for field. | `p8_p11_the_places_alone_give_back_the_index` |
| REQ-ACCEPT-009 | P9: one flipped byte is found by the check, that copy is set aside, and a fetch never serves the damaged bytes. | `p5_p9_damage_is_found_set_aside_and_repaired_both_ways` |
| REQ-ACCEPT-010 | P10: a correction (A superseded by B) stands until a person revokes it (a second correction of A is refused meanwhile); revoked, A is current again and may be corrected to C; an old volume made before the revocation, put back and attached, changes nothing of the current state, after a restart too, and the index rebuilt from the files equals the live one. | `p10_corrections_survive_an_old_volume_put_back` |
| REQ-ACCEPT-011 | P11: `rebuild-index` with the live index present finds them equal. | `p8_p11_the_places_alone_give_back_the_index` |
| REQ-ACCEPT-012 | P12: an approved removal waits while the other places are away and the copy stays; with them back it is carried out, the other copies kept. | `p12_a_removal_waits_for_its_proof` |
| REQ-ACCEPT-013 | P12 (b to g): removals asked of the governance through the API: one approver where the policy wants two, the same person twice, a copy unreachable, the unreachable override while it is not allowed, and a held object are each left out with their own typed reason and nothing changes; the plain approval counts the policy's approvers too; the right request is authorized into the holding area and can be cancelled there. | `p12_each_wrong_removal_is_refused_with_its_own_reason` |
| REQ-ACCEPT-014 | The side-by-side kill points: SIGKILL while copies stream to a volume, and right after a removal authorized by two people: after each restart no object is lost, the authorization stands, no place holds an object twice, no object counts more copies than it has, and the index rebuilt from the files equals the live one. | `kills_during_a_copy_to_a_volume_and_after_an_authorization_lose_nothing` |
| REQ-ACCEPT-015 | Read-only mode (`[api] read_only = true`, or `POST /v1/read_only` by a person): the status says `read_only`; inventory and queries are served; an offer, a volume attach, a fetch, a retention end and a removal request each answer `409 read_only`; the daemon does no work of its own; the places' file list (name, size, modification time) is the same before and after; a verify-only read-back of a place (`POST /v1/readback`) reads and hashes every copy listed there, reports a copy damaged by hand, keeps the result in the daemon's own folder (`GET /v1/readback`), and repairs nothing; turned off by a person, the daemon runs again. | `s9_read_only_serves_reads_and_refuses_every_change` |
| REQ-ACCEPT-016 | P13 (room): a place on a small file system fills during intake; intake routes around it and never stops: every offer gets its receipt, every object keeps whole copies on the other places, and the daemon keeps answering. (Alerts at fill thresholds, a bandwidth cap and time windows are not built in 1.0.0.) | `p13_a_full_place_is_routed_around_and_nothing_is_lost` |
| REQ-ACCEPT-017 | s3: with every copy of an object damaged, a recall of it fails, named, with its reason (`digest_mismatch` or `no_reachable_copy`), writes nothing and is not retried, while a whole object in the same job comes back. | `s3_a_recall_with_no_good_copy_fails_named_and_is_not_retried` |
| REQ-ACCEPT-018 | s7: at the end of an object's retention, the removal of its copies on attached places is authorized into the holding area; the copy on a removable volume is never part of it, whether the volume is taken out and unplugged or back and attached: it is left (`offline_only`) for a person to remove. | `s7_end_of_retention_never_touches_the_copy_on_a_volume` |
| REQ-ACCEPT-019 | P12 (g) to the end: a removal asked by two people is authorized, waits in the holding area for the governance's purge wait, is purged with its proof checked again, and its certificate, issued with the operator's key (`[api] certificate_key`), is listed for the object and verifies with no archive present; a certificate with a changed byte does not. | `p12_a_finished_removal_has_a_certificate_that_verifies_alone` |
| REQ-ACCEPT-020 | P9 (a fetch meets damage): with copies damaged and not yet checked, a fetch reads past them and delivers whole bytes; only after the job is final and every file delivered are the copies it could not read, or found not hashing to their name, asked to be checked (`Command::CheckCopy`, one copy each, nothing else at the place), each recorded in the job's `checks`; the archive sets them aside with their damaged bytes kept and writes them again, a missing copy is written again, and one that cannot be read (a folder in its file's place) is recorded as not counting and never served, but not written over, since the archive never removes what it did not write; the other copies at those places keep their last check. | `p9_a_fetch_past_damaged_unchecked_copies_serves_whole_bytes_and_has_them_set_aside` |
| REQ-ACCEPT-021 | A full archive says so: with every place full, an offer is answered 200 with outcome `not_accepted`, which is never a receipt (a receipt is `accepted` or `already_accepted`); the declined object is kept nowhere, and the daemon goes on answering. Every acceptance test counts its receipts by outcome, with a floor. | `a_full_archive_answers_not_accepted_and_never_a_receipt` |

## Removable volumes (smriti-store, smriti-engine)

A removable volume is a disk that is carried away and brought back. Store tests are in
`crates/smriti-store/tests/removable_volume.rs` and the label and manifest unit tests; engine
tests are in `crates/smriti-engine/tests/removable_volume.rs` and the unit tests of
`crates/smriti-engine/src/volume.rs`.

| Id | Requirement | Tests |
|---|---|---|
| REQ-VOLUME-001 | A removable volume is a place with the folder place's write recipe (create-only, fsync, no-replace rename, folder fsync, read-back), and passes the whole contract suite. | `a_volume_passes_the_whole_contract` |
| REQ-VOLUME-002 | A volume carries a label, written once and flushed: its id (equal to the place's id), the archive it belongs to, when it was first written and its media's declared life. The label is versioned plain text with exactly one byte form; any other bytes, and a label that disagrees with the place's id, are refused with a typed reason. | `a_label_round_trips_and_has_one_byte_form`; `other_bytes_are_refused_with_a_reason`; `the_label_and_manifest_follow_every_write_and_removal`; `a_label_that_disagrees_with_the_place_is_refused` |
| REQ-VOLUME-003 | A volume's manifest lists every file on it with its size and SHA-256. Each write and removal appends one line, flushed before the write or removal is reported done; folded, the manifest has one byte form, sorted by key. A last line cut short by a crash is left out and cut off before the next line; a file whose line was lost is listed when it is written again with the same bytes. | `a_log_folds_to_a_manifest_with_one_byte_form`; `a_line_cut_short_is_left_out_and_a_bad_line_is_refused`; `the_label_and_manifest_follow_every_write_and_removal`; `a_manifest_line_lost_to_a_crash_is_written_again` |
| REQ-VOLUME-004 | Recognition reads a mounted volume without writing to it and gives one of a closed set: ours, unknown (no label, also a folder place without one), another archive's, or ours with differences. | `recognition_tells_ours_unknown_and_another_archives_without_writing`; `a_folder_without_a_label_is_unknown_and_left_untouched` |
| REQ-VOLUME-005 | Recognition names the files listed but absent (missing), present but not listed (extra) and present with another size, or comparing hashes other bytes, than listed (changed), each sorted by key. | `files_edited_while_away_are_missing_extra_or_changed` |
| REQ-VOLUME-006 | The engine attaches a volume when the host says it is mounted and only then writes to it; when the host says it is gone the archive is told it is away: its copies stay as last seen, never missing, however long it stays away, and nothing is written to it. Attached again, it is recognised and checked again; attaching a volume already attached is refused. | `a_volume_is_attached_detached_to_away_and_attached_again` |
| REQ-VOLUME-007 | An unknown volume, or another archive's, is never written: attaching it reports what it is and leaves every byte as it was. Only a person's decision labels a blank volume; a volume with any label is never labelled over, and the person's own files on it are left as they are. | `an_unknown_volume_is_never_written_without_a_decision` |
| REQ-VOLUME-008 | On attach the engine recognises the volume, then checks every copy the index holds verified there, both without writing, and only then tells the archive the volume is reachable, so the writes waiting for it and the checks due run after the check. | `waiting_writes_run_only_after_the_read_only_check` |
| REQ-VOLUME-009 | On attach the engine asks the archive to check every copy on the volume now (`CheckPlace`): without any time passing, the archive's own checks record a deleted or changed copy, the damaged bytes are set aside and kept, and both copies are written again. Meanwhile the engine's own check doubts them: they are never the source of another copy until a read of the archive hashes them whole again. | `a_volume_edited_while_away_is_found_out_and_its_copies_checked` |
| REQ-VOLUME-010 | A volume's age runs from its label's first-written time by the host's clock; once it reaches the renewal age (default four years) or its media's declared life when shorter, one renewal warning event is given per run. | `an_old_volume_gives_one_renewal_warning`; `the_limit_is_the_renewal_age_or_a_shorter_declared_life` |
| REQ-VOLUME-011 | The removable-volume settings are named, with defaults and checks: `renewal-age-ms` (four years; one day to one hundred years), `media-life-days` (undeclared; at most one hundred years), `depth` (hashes), `folder` (`.smriti`; a dot and 1 to 63 letters, digits, `-`, `_`), `check-on-attach` (engine and archive), `checkout-alert-ms` (thirty days; one hour to one hundred years). Each change is a record with one byte form, and a value out of range is refused and never replays. | `a_folder_name_is_checked`; `every_change_round_trips_with_one_byte_form`; `values_out_of_range_are_refused`; `folder_depth_and_check_on_attach_are_settings` |
| REQ-VOLUME-012 | A setting is changed at run time by a recorded change (who, why, when), written create-only at every attached folder place; it takes effect at once, and a reopened engine replays the records to the same settings. | `a_renewal_age_changed_mid_run_takes_effect_and_replays` |
| REQ-VOLUME-013 | Volumes are registered and retired live by recorded changes, declared to the archive when registered; a retired volume is no longer attached, its copies and place stay; both replay. | `volumes_are_registered_and_retired_live_and_replay` |
| REQ-VOLUME-014 | A host may set its own recogniser (a trait) to add label checks; the default reads the label and compares the files with the manifest. | `a_hosts_recogniser_adds_its_own_label_checks` |
| REQ-VOLUME-015 | Custody is recorded by people: a volume's location, custodian, check-outs (taken by, to where, why) and check-ins (returned by, where kept, condition), each with who recorded it and when. Attaching a volume anywhere never changes its recorded location. | `custody_is_recorded_by_people_never_guessed_and_replays` |
| REQ-VOLUME-016 | Queries give where each volume is, who keeps it, its whole custody history, and the volumes checked out at least `checkout-alert-ms`, with one alert event per check-out; the history replays from the files. | `custody_is_recorded_by_people_never_guessed_and_replays` |
## The control API (smriti-api)

The wire contract is [control-api.md](control-api.md). Tests are the unit tests of
`crates/smriti-api/src` and `crates/smriti-api/tests/api.rs`, which start the server on a
temporary unix socket in front of an invented archive of two folder places.

| Id | Requirement | Tests |
|---|---|---|
| REQ-API-001 | Requests are HTTP/1.1 with a body only by `Content-Length`, a head of at most 16 KiB and a body of at most 1 MiB (`body_too_large`); every answer is JSON and closes the connection. | `a_request_is_read_with_its_query_headers_and_body` |
| REQ-API-002 | Object ids are 64 lowercase hex characters and place ids canonical lowercase UUIDs on the wire, both ways; other forms are refused. | `ids_read_back_and_refuse_other_forms` |
| REQ-API-003 | Every error is one of a closed set of codes, each with a fixed HTTP status, a `retryable` flag, a message, a path forward and details. | `every_code_has_a_status_and_a_path_forward` |
| REQ-API-004 | Every request carries the bearer token read from a file the operator made (refused at start if group or others can read it); a missing or wrong token is answered `401 unauthorized`; the comparison takes the same time wherever it differs; the token is never shown. | `only_the_exact_token_is_admitted`; `a_wrong_or_missing_token_is_refused` |
| REQ-API-005 | An offer reads and hashes the file, gives it to the archive, runs until the archive decided, and answers `accepted`, `already_accepted` or `not_accepted` with the copies. | `an_offer_shows_in_status_and_in_the_events_after_a_cursor` |
| REQ-API-006 | Offered files and adopted trees lie under the offer roots, fetch destinations under the fetch roots; other paths are refused (`path_not_allowed`, or `path_invalid` when not absolute or with `..`). | `reserved_endpoints_and_paths_outside_the_roots_answer_typed_errors`; `a_fetch_with_one_file_refused_ends_partly_failed_with_per_file_results` |
| REQ-API-007 | Every command carries an idempotency key; the answer to the first request with a key is kept on disk, across restarts, and given again (`Idempotent-Replay: true`) to the same key and body without carrying the command out again; the same key with another body is `idempotency_key_reused`; an answer that may succeed later is not kept. | `a_restart_goes_on_from_the_cursor_and_keeps_answers`; `a_paused_daemon_refuses_changes_until_resumed` |
| REQ-API-008 | Reserved endpoints answer `501 not_built` naming their feature; unknown paths `not_found`; a known path with the wrong method `method_not_allowed`. | `reserved_endpoints_and_paths_outside_the_roots_answer_typed_errors` |
| REQ-API-010 | Status answers the stream, the window of numbers, the state, the places, the counts, the 3-2-1 picture and which features are built. | `an_offer_shows_in_status_and_in_the_events_after_a_cursor` |
| REQ-API-011 | Events are numbered from 1 without holes; a read after a cursor answers the events after it in order; with none, it waits up to `wait_ms` for the next one; every event a command caused carries its idempotency key and person. | `an_offer_shows_in_status_and_in_the_events_after_a_cursor` |
| REQ-API-012 | The event stream survives a restart: the same stream id, numbers going on from the last, never renumbered, so a host reads on from its cursor. | `a_restart_goes_on_from_the_cursor_and_keeps_answers` |
| REQ-API-013 | A cursor older than the kept window, or ahead of the last number, is answered `410 cursor_too_old` with the window, never a partial list. | `a_cursor_outside_the_kept_window_is_a_typed_error` |
| REQ-API-015 | A fetch is a queued job; each item ends `sent` (a new file, never over another, every byte hashed to the object id; a destination already holding exactly those bytes counts as sent), `refused` (final at once) or `failed` (after at most three tries); the job ends `done`, `partly_failed` or `failed` and never runs again. | `a_fetch_with_one_file_refused_ends_partly_failed_with_per_file_results` |
| REQ-API-016 | A job answers its progress (items and bytes done and in all, rate, time left), counts, per-item results and reasons; a finished job cannot be cancelled (`job_finished`). | `a_fetch_with_one_file_refused_ends_partly_failed_with_per_file_results` |
| REQ-API-017 | While paused the daemon starts no background work and refuses commands that change the archive with `paused`; resume lets them through. | `a_paused_daemon_refuses_changes_until_resumed` |
| REQ-API-018 | A hold has a number, kind, reason, person and moments; the archive holds the object while any hold on it is open; holds are listed in number order. | `holds_places_and_approvals_are_taken_and_shown` |
| REQ-API-019 | Attach and detach reach the archive for configured places only; the places list shows each place's tree nodes and whether it is attached, in place id order. | `holds_places_and_approvals_are_taken_and_shown` |
| REQ-API-020 | An approval names its approvers and reason and reaches the archive as a person's decision; an unknown place is `unknown_place`. | `holds_places_and_approvals_are_taken_and_shown` |
| REQ-API-021 | Object lists are paged with an opaque cursor in a stated order (ascending id, or oldest check first) and filtered by state; a cursor the list did not give is `bad_request`. | `object_lists_are_paged_in_a_stated_order`; `holds_places_and_approvals_are_taken_and_shown` |
| REQ-API-022 | Conflicts of the journals are listed, previewed and resolved through the API with the engine's own functions, in their closed set of kinds and choices; a preview writes nothing; a choice that does not fit answers `conflict_choice_not_allowed` with the allowed ones; resolving again with the same choice answers `already: true`; after a resolution the archive opens again. | `a_conflict_is_listed_previewed_and_resolved_once` |
| REQ-API-023 | Every setting is read with its value, default, range and whether it is live; a change is checked as a whole (unknown key, wrong type, out of range, not live, mismatch) and on any problem nothing changes; a valid change is journaled before it takes effect, takes effect without a restart, writes `config.changed` with the person and key, and is kept across restarts. | `settings_are_read_changed_live_as_a_whole_and_kept` |
| REQ-API-024 | A place's medium, disks that form one device, removable volumes attached and detached, and corrections (one object superseding another) are taken through the API with the engine's own functions: features `media`, `volumes` and `corrections` are built; a bad value is a field error, a refusal of the archive is typed, and each change is an event. | `media_volumes_and_corrections_are_taken_through_the_api` |
| REQ-API-025 | `POST /v1/offer/upload` takes an object's bytes in the request (at most 64 MiB): they are written, synced, to the home's intake folder under their SHA-256 and offered from there; the answer is the offer's (a receipt when its outcome is accepted or already accepted), the waiting copy goes once answered, a resend with the same key replays the answer, and bytes that are not the `Smriti-Sha256` given are refused with `digest_mismatch`. | `bytes_uploaded_in_the_request_are_kept_and_their_answer_is_the_receipt` |
| REQ-API-026 | Retention by label (`[[api.retention]] label = "key=value"`, `days`): an object newly accepted with a rule's label (the first rule that matches) has its retention end set to that many days from its offer, journaled as `POST /v1/retention/set` would; an object with no matching label gets none. | `an_offer_with_a_retention_rules_label_is_kept_for_its_days` |
| REQ-API-027 | A refusal of the key ring answers `409 escrow_missing` (retryable) while a tenant's key is missing or not escrowed, `400 bad_request` for a `tenant` label that names no tenant, and `409 key_refused` otherwise with the ring's code in `details.reason` (`tenant_mismatch`, `key_destroyed`, ...). | `key_refusals_have_their_own_codes` |
