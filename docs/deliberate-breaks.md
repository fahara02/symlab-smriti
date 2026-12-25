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

## Corrections, the anchored head, views and the share lock

Run the same way (a throwaway copy on the build machine, release build, the real source never
changed), with the files under `crates/smriti-engine/tests/` and `crates/smriti-views/tests/`.

| Promise | Change | Caught by (failed / tests in the file) |
|---|---|---|
| Retiring only hides (guarantee 3; REQ-CORR-002) | `smriti-core/src/model/object.rs`: a correction marks every copy of the retired object removed | `corrections.rs`: `a_correction_retires_links_both_ways_and_keeps_every_copy` ("copy … Verified") (1 of 3) |
| The link is kept both ways (REQ-CORR-001, -005) | `model/object.rs`: the successor does not record what it supersedes | `corrections.rs`: `a_correction_retires_links_both_ways_and_keeps_every_copy` (1 of 3); `simulation.rs` with 40 seeds: seeds 3, 4, 9, 15, 24, 30 ("object … does not name object … it supersedes") |
| Another chain is refused (REQ-HEAD-003) | `smriti-engine/src/anchor.rs`: the anchored record's hash is not compared | `head_anchor.rs`: `another_chain_under_the_same_names_is_refused` ("the engine opened") (1 of 6) |
| A journal behind its head is refused (REQ-HEAD-002) | `anchor.rs`: a missing anchored record below the head opens as fresh | `head_anchor.rs`: `a_journal_behind_the_head_is_refused_and_a_person_chooses` (1 of 6) |
| No view from bare files (REQ-VIEW-006) | `smriti-views/src/build.rs`: signs of a journal are ignored | `views.rs`: `a_place_with_signs_of_a_journal_but_no_record_stops_journal_missing` (built a view) (1 of 5) |
| Retired objects are hidden (REQ-VIEW-002) | `build.rs`: retired objects are shown | `views.rs`: `the_view_shows_current_objects_by_name_and_hides_retired_and_withdrawn`, `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` (2 of 5) |
| Unaccounted copies are counted (REQ-VIEW-003) | `build.rs`: copies the index does not know are not counted | `views.rs`: `copies_the_journal_does_not_account_for_are_counted_and_never_shown` (1 of 5) |
| No silent copy (REQ-VIEW-004, -005) | `build.rs`: a refused reflink is copied without a person's permission | `views.rs`: `a_refused_reflink_stops_typed_and_nothing_is_copied` ("copied: 2") (1 of 5) |
| A whole switch (REQ-VIEW-008) | `build.rs`: the new tree is kept after an error | `views.rs`: `a_refused_reflink_stops_typed_and_nothing_is_copied`, `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` (2 of 5) |
| The lock is created once (REQ-LOCK-001, -004) | `lock_file.rs`: create-or-truncate instead of a no-replace create | `lock.rs`: five tests, among them `two_engines_racing_for_a_free_lock_never_both_hold_it` ("Lost") and `the_lock_is_created_once_and_names_its_holder` ("Held") (5 of 7) |
| Staleness by the share's clock (REQ-LOCK-005) | `lock.rs`: age from the holder's written moment and the local clock | `lock.rs`: `clocks_of_hosts_hours_apart_never_decide_staleness` (took over a fresh lock), `a_lock_left_by_a_power_cut_is_taken_over_when_stale`, `engines_racing_to_take_over_a_stale_lock_never_both_win` (3 of 7) |
| The lock is confirmed before a switch (REQ-LOCK-006) | `switch.rs`: no confirmation before the rename | `views.rs`: `a_rebuild_switches_whole_and_a_lost_lock_leaves_the_old_view` (switched without the lock) (1 of 5) |
| A takeover never removes a fresh lock (REQ-LOCK-004) | `lock.rs`: the takeover guard is not taken | `lock.rs`: `engines_racing_to_take_over_a_stale_lock_never_both_win`, three runs out of three (an error on the guard of another taker) (1 of 7) |

### A fault the tests found in the lock

The first takeover renamed the stale lock aside and, when the file taken was not the one judged
stale, put it back. `engines_racing_to_take_over_a_stale_lock_never_both_win` failed: while the
folder was briefly without a lock, a third engine created one, the put-back failed, and the
engine that had truly taken over found its lock "Lost" at release. Takeovers now run under a
guard created with a no-replace create; the guard's holder removes the lock only if it still
holds the very bytes judged stale.

### A fault the Samba test found in the setup

On one Samba folder used from its disk and through a CIFS mount (vers=3.0, `cache=strict`), the
mount's side took over a live lock: it held a leased, cached copy of the lock file, and
renewals written on the disk did not break the lease. With `veto oplock files =
/.smriti-share-*/` on the share both two-sided tests pass; the setting is required in
[corrections-and-views.md](corrections-and-views.md).
## Sync promises (smriti-sync)

Each sync promise was broken once on purpose (10 changes, all 10 caught) in a throwaway copy on the build machine (release
build), by one textual change applied with a script, and its attack file run against it. Paths
are under `crates/smriti-sync/src/` unless named; tests under `crates/smriti-sync/tests/`.

| # | Promise | Change | Caught by (failed / tests in the file) |
|---|---|---|---|
| S1 | The difference is found exactly | `cell.rs`: a cell is pure on its count alone; the check is not compared | `comparison.rs`: `every_difference_from_none_to_thousands_is_found_exactly`, `the_cells_on_the_line_follow_the_difference_not_the_archive`, `a_difference_larger_than_the_budget_splits_and_never_holds_more_than_the_budget`, `a_lossy_line_with_cuts_changes_the_cost_but_not_the_answer`, `a_set_that_changes_during_the_comparison_starts_it_again_and_never_mixes` (5 of 6) |
| S2 | The cost follows the difference | `compare.rs`: every want is `block_max` cells, whatever was taken | `comparison.rs`: `the_cells_on_the_line_follow_the_difference_not_the_archive` (cells sent per difference), `a_set_that_changes_during_the_comparison_starts_it_again_and_never_mixes` (2 of 6) |
| S3 | Bounded memory | `compare.rs`: a part's budget is unlimited, so it never splits | `comparison.rs`: `a_difference_larger_than_the_budget_splits_and_never_holds_more_than_the_budget` (no split) (1 of 6) |
| S4 | Never two sets mixed | `compare.rs`: a changed teller snapshot is ignored | `comparison.rs`: `a_set_that_changes_during_the_comparison_starts_it_again_and_never_mixes` (1 of 6) |
| S5 | No byte taken unverified (pieces) | `transfer.rs`: a piece is taken without its proof | `transfer.rs`: `pieces_changed_on_the_line_are_never_written_and_objects_arrive_whole` ("unverified bytes written") (1 of 7) |
| S5 | No byte taken unverified (whole) | `transfer.rs`: the whole SHA-256 is not compared with the id | `transfer.rs`: `a_source_whose_copy_is_damaged_is_never_accepted` (the accepted bytes are not the object's) (1 of 7) |
| S6 | Never the same bytes twice | `transfer.rs`: the sender serves every request, seen or not | `transfer.rs`: `a_line_that_repeats_frames_never_makes_the_sender_send_a_piece_twice` ("each piece sent once") (1 of 7) |
| S6, S7 | Resumable; a verified piece never asked again | `transfer.rs`: the receiver asks again from piece 0, written pieces included | `transfer.rs`: `a_cut_in_the_middle_costs_only_the_pieces_in_flight`, `a_line_that_repeats_frames_never_makes_the_sender_send_a_piece_twice`, `a_source_whose_copy_is_damaged_is_never_accepted` (3 of 7) |
| core | A page over its limit is refused | `smriti-core/src/archive/comparing.rs`: the page's length is not checked | `smriti-core/tests/compare.rs`: `a_page_over_its_limit_or_out_of_order_is_refused_and_ends_the_comparison` (1 of 4) |
| S8 | Nothing throws | `wire_reader.rs`: fixed bytes are read by indexing, without a check | `nothing_throws.rs`: `random_and_damaged_bytes_give_typed_errors_from_the_decoder` (a panic at the indexing line) (1 of 2) |

The first run of S8's break was not caught: every damaged frame was dropped by its tag before
it was parsed. A hostile peer can tag anything, so the test now also sends cut and random
bodies with a valid tag (`seal`); the break is caught since.
