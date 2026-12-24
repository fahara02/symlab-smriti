# Requirements

Numbered requirements, each covered by at least one test that names it in a comment right above
it (`// covers: REQ-…`). `cargo xtask check` fails when a requirement has no test, or a test names
an id that is not listed here.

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
