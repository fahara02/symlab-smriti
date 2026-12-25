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
| REQ-ENGINE-008 | Every disagreement of the journals is listed for a person, in words: what kind, which record, the records around it, and every place's reading side by side with its moment and facts. A preview shows what a choice would do without writing. Resolving by a named choice carries it out in the journal files (every byte kept) and records who decided, why and when at every place; the engine then opens with the same index (or, after a new writer, takes the objects again). A wrong id or a choice that does not fit is a typed error naming what is allowed; the same decision twice does nothing again; a deferred conflict leaves the rest working under a new writer. | `two_places_edited_differently_are_listed_previewed_resolved_and_reopened`; `keeping_both_gives_the_other_readings_corrections_again`; `deferring_keeps_the_rest_working_until_decided`; `a_gap_is_resolved_from_an_old_disk_or_by_a_new_writer` |
| REQ-ENGINE-009 | The kinds of disagreement are a closed list; every stop of the core's merge maps to kinds without a wildcard; every kind has choices and a recommended one; random damage and edits at random places always end, after the recommended choices, in a clean merge with every guarantee. | `every_kind_has_a_way_forward_and_every_stop_has_kinds`; `random_damage_ends_in_a_clean_merge_after_the_recommended_choices` |
| REQ-ENGINE-010 | The same journals at the same places give the same conflicts, in the same order, with the same ids; the same resolution writes the same bytes. | `the_same_journals_give_the_same_conflicts_ids_and_bytes` |
| REQ-ENGINE-011 | The engine's index keeps its memory bounded whatever the archive's size: records wait in a table in memory up to a byte budget, then merge into a sorted run of pages on disk, read through a page cache with a byte budget; its canonical bytes, records and scan answers are the same whatever the budgets; at 100,000 and 1,000,000 objects its peak resident memory stays under 64 MB. | `a_paged_index_gives_the_same_bytes_records_and_scans_as_one_in_memory`; `the_index_of_100k_and_1m_objects_stays_under_64_mb` (ignored by default; run with `--ignored` on the build box) |
| REQ-ENGINE-012 | A page of the index torn or changed on disk is found by its hash when read and never trusted: a lookup reports it, never a wrong record, and no canonical bytes come from a torn index. | `a_torn_page_is_found_and_never_trusted` |
| REQ-ENGINE-007 | The rebuild of the index of 100,000 adopted objects from the places' files gives the same bytes as the index before; its peak resident memory and time are measured in a child process. | `rebuild_100k_files_from_the_files` (ignored by default; run with `--ignored` on the build box) |
| REQ-ENGINE-008 | A place spec's medium and offline mark are declared at opening when the journal does not have them yet, a group of disks is declared through the engine, and the engine gives the 3-2-1 picture of each object and of the archive; the index rebuilt from the files gives the same media, groups and picture. | `the_engine_declares_media_and_groups_and_gives_the_three_two_one_picture` (`tests/status.rs`) |
| REQ-LABEL-003 | Through the engine, labels are set at the offer and changed later; a change the fold would skip is refused with its typed problem; the labels are rebuilt from the files with the index, and `label_history` reads every change back from the journals, in order. | `labels_are_kept_and_queries_group_and_simulate_by_them` (`tests/queries.rs`) |
| REQ-QUERY-001 | `status_by_label` gives counts and bytes by value of a key (objects without it first) and protection (protected, below target, at risk, lost), in that order; it keeps at most `groups_max` groups and fails with `TooManyGroups` beyond; the same index gives the same rows. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-002 | `lost_if` gives, in id order, the objects that would keep fewer valid copies than a bound if every place under a site, device or volume were lost (a disk of a group stands for its whole device); an undeclared node is `UnknownNode`. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-003 | `below_target` gives, in id order, the objects below their target, optionally only those with one label value; `oldest_check_by_label` gives, for each value, the verified copy checked longest ago. | `labels_are_kept_and_queries_group_and_simulate_by_them` |
| REQ-QUERY-004 | Every query reads one record at a time and gives its rows to a visitor that can stop it; a key that is not valid is a typed error. | `labels_are_kept_and_queries_group_and_simulate_by_them` |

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
