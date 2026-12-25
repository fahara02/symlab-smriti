# Deliberate breaks

A test that never fails proves little. For each guarantee, the core was broken once on purpose,
in a throwaway copy on the build machine, and the guarantee's attack file was run against it
(release build). Each change below made the named tests fail; the real source was never changed. The table
was run again after the narrow-field fault was added (commit `5aadec8`) with the same results.
Paths are under `crates/smriti-core/src/`, tests under `crates/smriti-core/tests/guarantees/`.
The exact change is also written at the end of each attack file, under "Deliberate break".

| # | Guarantee | Change to the core | Caught by (failed / tests in the file) |
|---|---|---|---|
| 1 | No silent loss | `model/object.rs`: a check that finds a copy missing drops its copy record | `no_silent_loss.rs`: `files_damaged_removed_and_hidden_at_random_never_drop_an_entry_or_a_copy_record` ("a copy record vanished"), `a_missing_copy_is_revived_only_by_a_check_that_began_later` (2 of 4) |
| 2 | Accepted means durable | `archive/writing.rs`: the receipt is given when the file is published (before the folder flush, read-back and commit) | `accepted_means_durable.rs`: `the_receipt_comes_only_after_every_step_of_the_recipe_and_the_commit` ("receipt before its record was committed"), `a_crash_after_any_step_of_a_run_leaves_no_receipt_without_durable_bytes`, `a_place_that_silently_cuts_one_kind_short_gives_no_receipt_and_no_counted_copy`, `copies_cut_short_after_they_were_counted_are_found_by_the_scrub_and_repaired_elsewhere` ("receipt ... before the recipe ended") (4 of 6) |
| 1, 2 | No silent loss; accepted means durable (a place that silently cuts one kind of object short) | `archive/writing.rs`: trust the place's answer and skip the read-back: a flushed folder counts as stored | `accepted_means_durable.rs`: `a_place_that_silently_cuts_one_kind_short_gives_no_receipt_and_no_counted_copy` ("seed 21: receipt for object 5 at place 1 before the recipe ended"), `copies_cut_short_after_they_were_counted_are_found_by_the_scrub_and_repaired_elsewhere` ("seed 22: receipt ... before the recipe ended"), `the_receipt_comes_only_after_every_step_of_the_recipe_and_the_commit` ("receipt before read back"), `a_crash_after_any_step_of_a_run_leaves_no_receipt_without_durable_bytes` (4 of 6); `no_silent_loss.rs`: `files_damaged_removed_and_hidden_at_random_never_drop_an_entry_or_a_copy_record` (1 of 4) |
| 3 | The original is never replaced | `archive/writing.rs`: a publish mismatch (a name with other bytes) is taken as the copy stored | `original_never_replaced.rs`: `a_mismatch_is_recorded_as_damage_never_as_a_copy`, `foreign_bytes_under_the_name_are_kept_aside_and_never_written_over` (2 of 3) |
| 4 | Copies counted by what fails together | `ledger/count.rs`: copies are counted per volume (folder) whatever the counting level | `copies_counted_by_domain.rs`: `two_folders_on_one_disk_count_once_at_the_device_level`, `repair_fills_distinct_devices_and_never_a_second_folder_on_one_disk` (2 of 6) |
| 4 | Copies counted by what fails together (disks declared as one device) | `model/places.rs`: `node_at` ignores the groups of disks, so each disk of a striped set counts as a device | `copies_counted_by_domain.rs`: `disks_of_one_striped_set_count_as_one_device`, `repair_never_puts_a_second_copy_on_one_striped_set` ("count of": the simulator's own count from the definition disagrees), `groups_that_do_not_fit_the_tree_are_refused` (3 of 9) |
| 5 | Removal needs proof | `archive/removal.rs`: witnesses are never held | `removal_needs_proof.rs`: `two_engines_racing_to_remove_never_leave_fewer_copies_than_the_rule` ("leaves 1 devices"), `a_removal_runs_with_held_and_freshly_checked_witnesses_inside_their_holds`, `a_holder_restart_makes_its_hold_unknown_and_the_removal_waits_for_a_fresh_one` (3 of 7) |
| 6 | The files are enough | `journal/chain.rs`: check outcomes are left out of the record, while the commit still gives them to the index | `files_are_enough.rs`: `a_calm_year_and_faulty_years_rebuild_from_the_files_byte_for_byte` (1 of 2) |
| 7 | History survives a restore | `journal/merge.rs`: when readings of one record differ, the first wins instead of a stop | `history_survives_restore.rs`: `a_line_edited_at_one_place_stops_for_a_person_who_resumes_under_a_new_writer` (1 of 4) |
| 8 | No starvation | `plan/scheduler.rs`: strict priority, the cycle always starts with new work | `no_starvation.rs`: `a_stream_of_new_work_never_starves_the_checks` ("Repair waited 73 > 72") (1 of 1) |
| 9 | Every stop is survivable | `archive/writing.rs`: the receipt is written at the read-back, before the journal record is committed | `every_stop_survivable.rs`: `a_crash_after_every_step_keeps_every_guarantee` ("accepted object has no entry"), `temporary_files_of_earlier_runs_are_cleaned_and_their_answers_refused` (2 of 2) |
| 10 | Bounded | `plan/queue.rs`: a full queue grows instead of refusing | `bounded.rs`: `a_full_queue_refuses_and_nothing_passes_its_budget` (1 of 2) |
| 11 | Nothing throws | `encoding/reader.rs`: a byte is read by indexing, without a check | `nothing_throws.rs`: `random_bytes_give_typed_errors_from_every_decoder` ("index out of bounds") (1 of 2) |
| 12 | Keeps working | `archive/deadlines.rs`: no wish is ever given up | `keeps_working.rs`: `a_wish_never_answered_is_given_up_at_its_deadline`, `a_place_that_fails_every_wish_does_not_stop_the_others` ("stuck at one moment") (2 of 3) |
| 13 | Action faults don't halt | `archive/answers.rs`: failed wishes are not listed in the step's failures | `action_faults_dont_halt.rs`: `every_wish_failing_fills_the_failures_and_the_archive_goes_on` (1 of 1) |
| 14 | Atomic | `archive/machine.rs`: a step that met a fault still gives out its events and wishes | `atomic.rs`: `a_fault_gives_out_nothing_and_the_files_give_back_the_state_before` (1 of 1) |
| 15 | Idempotent | `archive/answers.rs`: an answered wish stays in flight | `idempotent.rs`: `answers_and_offers_sent_twice_count_once` (1 of 1) |
| 16 | One step at a time | `journal/chain.rs`: a record takes the clock's number instead of the next | `one_step_at_a_time.rs`: `answers_in_random_orders_commit_in_number_order_with_receipts_after_commits` (1 of 1) |

## Faults the simulator found in the core

Found while the simulator was written, each fixed, with the simulator seed that found it still in
the default run:

- **Repair could not start when no verified copy was left.** All copies of an object were marked
  missing or damaged, while a sound copy existed at a place (an old disk restored, or a copy whose
  facts were lost in a crash). Repair needs a verified source, and nothing re-checked missing
  copies. Now, when no verified copy is left, each missing copy and each place with no record is
  checked once per stay, and the repair scan offers such objects (seed 8).
- **A set-aside slot ignored later reads.** After a damaged file was moved aside, a torn rewrite
  there was never recorded, so the slot was written again and again (seed 30).
- **A publish mismatch was taken as damage of the original.** A torn temporary file mismatches a
  sound original too; the core recorded the original as damaged and moved it aside, so the object
  lost its last named copy (the bytes were kept aside, never deleted). Now a mismatch leads to a
  check of the file there, and only damage seen by the archive in the same stay lets a file be
  moved aside (seed 133).
- **A set-aside slot was never looked at again.** An old disk brought a sound file back into a
  slot whose damaged file had been moved aside, while the only other copy became unreadable.
  Set-aside slots are now checked again, like missing ones, when no verified copy is left
  (seed 493).
- **A file left under an offered object's name blocked its acceptance for ever.** A place with
  a field too narrow for one kind of object had left cut-short files under the object's name at
  every place; an offered object gave each place up on the name mismatch, so after the field was
  repaired the object could never be accepted. The index has no copy of an offered object, so the
  file there is now moved aside (kept) and the name written (seed 4, after the narrow-field fault
  was added).
- **Scans fetched the same objects again and again.** The repair scan started from the top with a
  small queue and the check scan returned copies at places that were away. The scan wish now names
  the attached places, and the index returns only objects a wish could help.

## Places, sealing and the drill

Each break below was made in a throwaway copy of the workspace by `scripts/deliberate-breaks.sh`
(on the build machine, with the local MinIO server of `scripts/s3-test.sh`), and the named
attack test was run against it. The real sources were never changed. Each was caught.

| Break | Change | Caught by |
|---|---|---|
| S3 create without condition | `s3/put.rs`: the `PUT` is sent without `If-None-Match: *` | `s3_contract.rs`: `the_s3_place_passes_the_whole_contract`, `the_s3_place_with_legal_holds_passes_the_whole_contract`, `the_sealed_s3_place_passes_the_whole_contract` (contract `create_only`: the original was replaced) |
| S3 removal leaves the bytes | `s3/lock.rs`: delete without the version id (a bare delete hides the object behind a marker, past its lock) | `a_retention_lock_refuses_removal_even_after_a_restart_until_it_passes`, `a_legal_hold_of_another_instance_refuses_removal` |
| S3 listing in the store's order | `s3/list.rs`: a level's names are not sorted | `the_listing_is_in_component_order_not_the_stores_byte_order` and the three whole-contract tests (contract `listing`) |
| Seal key on the place | `seal/key.rs`: the key file's location is not checked | `sealed_contract.rs`: `a_key_file_inside_the_place_is_refused` |
| Seal without the last-chunk flag | `seal/stream.rs`: every chunk is sealed as not last | `seal::stream::tests::changes_cuts_and_wrong_keys_are_refused` (a cut at a chunk boundary opened as a whole file) |
| Seal compares sealed bytes | `seal/mod.rs`: on `Exists`, the sealed bytes' comparison is trusted instead of the plain hash | `the_sealed_folder_passes_the_whole_contract` (contract `create_only`: the same plain bytes offered again were reported as other bytes) |
| External trusts any digest header | `external/mod.rs`: a digest header always matches | `external_place.rs`: `checks_use_the_digest_header_or_hash_the_whole_object` |
| External writes through | `external/mod.rs`: `hold` sends a `PUT` before refusing | `every_write_hold_and_removal_is_refused_and_never_sent` (the server saw a request) |
| Drill trusts the record's verdicts | `drill/record.rs`: verdicts are not recomputed from the results | `drill.rs`: `a_changed_or_falsely_signed_record_does_not_verify` |
| Drill sample ignores the seed | `drill/sample.rs`: objects are taken in id order | `drill::sample::tests::the_same_seed_gives_the_same_sample_whatever_the_order` |
| Drill proves a damaged copy | `drill/mod.rs`: a copy with another hash counts as restored | `damage_loss_and_an_unknown_object_are_typed_results_and_a_sealed_place_is_proved` |
