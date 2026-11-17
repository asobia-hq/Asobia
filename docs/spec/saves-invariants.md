# Save engine invariants

These are the promises the save engine (`crates/asobia-saves`) keeps. Each
one is a test, and the code is written to make the test pass, not the other
way round. If a change needs to break an invariant, the change is wrong.

The last column names the tests that check the invariant today. "Planned"
means the code that needs it does not exist yet.

| # | Invariant | Tests |
|---|---|---|
| 1 | Taking a snapshot never changes the game's files. | `capture::tests::a_snapshot_reads_the_game_files_and_changes_nothing` |
| 2 | An object written to the vault never changes. | `vault::objects::tests::stored_objects_never_change` |
| 3 | A restore starts only after a complete `pre_restore` snapshot. | `restore::tests::restore_needs_a_complete_pre_restore_of_the_same_game`, `restore::tests::a_file_changed_since_the_pre_restore_is_refused`, `restore::tests::a_file_outside_the_scan_is_never_replaced_without_a_backup`, `restore::tests::a_damaged_backup_is_refused` |
| 4 | After a restore, the files on disk equal the snapshot manifest byte for byte. | `restore::tests::restore_puts_the_snapshot_back_and_undo_takes_it_back`, `restore::tests::a_result_that_does_not_match_is_rolled_back` |
| 5 | After "undo restore", the files equal the state before the restore. | `restore::tests::restore_puts_the_snapshot_back_and_undo_takes_it_back`, `restore::tests::a_name_in_other_letters_comes_back_as_it_was`, `restore::tests::finding_8_an_excluded_snapshot_file_is_not_restored_so_undo_can_take_it_back`, `restore::tests::finding_6_a_stuck_journal_blocks_only_its_game_and_can_be_abandoned` |
| 6 | A crash at any point leaves either the old or the new state, and the vault stays readable. | `crash_tests::*` (create, snapshot, snapshot of a scan, export, restore, recovery of a restore) |
| 7 | Garbage collection never deletes an object referenced by a manifest, and never deletes anything without the quarantine. | planned (GC) |
| 8 | Retention never touches pinned snapshots, recent `pre_restore` snapshots or the only snapshot of a game. | planned (retention) |
| 9 | No operation writes outside the resolved save roots and the vault (and the export folder the user picked). | `names::tests::accepted_paths_stay_inside_the_base` (proptest), `placeholders::tests::folder_rule_folder_round_trips` (proptest), `export::tests::*`, `restore::tests::a_link_on_the_way_is_refused_before_any_change`, `restore::tests::a_link_where_a_file_goes_is_never_replaced`, `restore::tests::nothing_is_restored_into_the_vault`, `restore::tests::recovery_refuses_a_root_that_moved` |
| 10 | An incomplete snapshot is always marked incomplete. | `writer::tests::a_skipped_failure_makes_it_incomplete`, `writer::tests::a_failed_add_makes_it_incomplete`, `manifest::tests::complete_with_a_failed_file_is_rejected`, `capture::tests::*` (busy, changing, vanished files) |
| 11 | The database can be rebuilt from the vault without losing snapshots. | planned (reindex) |
| 12 | Nothing is ever written into a store client's folder. | the scan and the snapshot only read (invariant 1); restore refuses `<root>`, `<winDir>` and known client folders under other placeholders: `restore::tests::store_and_system_folders_and_odd_roots_are_refused`, `restore::tests::finding_4_store_client_folders_are_refused_whatever_the_placeholder` |

Not numbered, but kept just as strictly:

- The vault never deletes a file it did not create. Only drafts named
  `<uuid>.part` are deleted (`vault::tests::a_users_tmp_folder_is_not_a_half_made_vault`,
  `vault::tests::only_draft_names_are_cleared_from_tmp`), and a restore's
  own journal when it is finished.
- Restore deletes a user's file only after a checked restore, and only
  when its content hashes to an intact object of the `pre_restore`
  snapshot. Anything it cannot prove or put back is kept and reported
  (`restore::tests::a_file_that_cannot_go_back_is_kept_and_reported`).
- Restore never touches a file the snapshot skipped, a file of a root the
  snapshot did not look at, or a file of the vault
  (`restore::tests::skipped_paths_and_other_roots_are_left_alone`,
  `restore::tests::the_vault_inside_a_save_folder_is_left_alone`).
- Restore removes a current file only when the target snapshot is
  complete and its recorded rules cover the file; a snapshot without
  recorded rules removes nothing
  (`restore::tests::finding_1_a_snapshot_that_lost_a_root_removes_nothing`,
  `restore::tests::finding_1_files_outside_the_snapshots_rules_are_never_removed`,
  `restore::tests::finding_1_a_snapshot_without_rules_removes_nothing`).
- After a restore says `committed`, the user's old files are deleted only
  when the disk shows the restore in place and this vault holds their
  content (`restore::tests::finding_2_committed_recovery_checks_the_disk_not_the_journal`,
  `restore::tests::finding_2_an_old_file_is_kept_when_this_vault_lacks_its_object`).
- A journal whose work folder cannot be found is never deleted
  (`restore::tests::finding_7_a_journal_whose_work_folder_is_missing_is_never_deleted`).
- No snapshot of a game is taken while its restore is unfinished
  (`restore::tests::finding_5_drafts_sit_next_to_their_targets_and_are_never_scanned`).
- A damaged object is never reused by a new snapshot
  (`vault::objects::tests::storing_again_heals_a_damaged_object`).
- One bad file costs that file, not the snapshot: a name that clashes on
  Windows or an unreadable file is left out and the snapshot says it is
  incomplete (`writer::tests::a_case_clash_costs_one_file_not_the_snapshot`).
- No file a rule matches is dropped silently: an odd name, an excluded
  folder or a folder that cannot be listed is recorded as skipped
  (`scan::tests::*`). The one deliberate gap: a link met only through a
  wildcard, with more rule to come, is passed over (see
  `docs/spec/save-paths.md` for why).
- Links are never followed while scanning, and a link the rule names or
  completes makes the snapshot incomplete
  (`capture::tests::a_linked_save_folder_makes_it_incomplete`).
- Two different files are never taken for one: the scan compares real
  paths byte for byte (`scan::tests::names_differing_only_in_case_are_both_reported`).
- The vault never backs itself up, however it is reached
  (`capture::tests::the_vault_never_backs_itself_up`,
  `capture::tests::the_vault_is_recognised_however_it_is_reached`).
- A snapshot that looked at nothing is never complete: a missing root, a
  folder the computer has but cannot find, or no applicable rule at all
  (`scan::tests::a_missing_or_unavailable_root_is_lost`,
  `scan::tests::a_scan_where_no_rule_applies_is_not_complete`).
- Writing outside the vault never renames over an existing file. Restore
  moves by hard link and unlink, which cannot replace even a file written
  at that moment (`fs::tests::finding_3_move_no_replace_moves_but_never_replaces`,
  `restore::tests::finding_3_a_move_never_replaces_a_file_written_in_between`);
  where there are no hard links, and in export, it is check-then-rename.
- A damaged object never reaches a final file name outside the vault
  (`export::tests::a_damaged_object_never_reaches_its_final_name`).

## What "crash" means in the tests

The crash tests stop the vault after its N-th file system operation, for
every N, and then reopen the vault with the real file system. This models
the process being killed. It does not model a power cut that reorders
writes inside the disk cache. For that the vault syncs every file before
renaming it and syncs the folder after the rename. On Windows the folder
sync is not possible through the standard library, so there a rename is
only as durable as NTFS makes it; a real folder flush is planned for
`asobia-platform`.

## Rules that follow from the invariants

- The vault only ever creates files. The only things it deletes are its
  own drafts. The only things it replaces are damaged objects, by an
  intact copy of the same content (same hash), and labels (game passports,
  device names). An object found damaged right after writing is moved to
  `damaged/`, not deleted.
- A file becomes visible under its final name only by a rename, after its
  content is complete and synced. Outside the vault (export and restore)
  the content is also checked against its hash before the rename.
- Objects are written before the manifest that references them. A manifest
  therefore never points at a missing object, even after a crash.
- Paths inside manifests are relative and checked (see
  `docs/spec/vault-format.md`). Code that turns a manifest path into a real
  path must go through `RelPath::under`, never through string joining.
- The save engine touches the disk only through its `Fs` trait.
  `cargo xtask check-deps` enforces this.

## Mutation testing

`cargo mutants -p asobia-saves` changes the code in small ways and checks
that some test fails. Last run (17.11.2026): of 129 working mutants, 113
make a test fail, 6 make the tests hang (also a catch), and 1 more is
caught by a test added after the run: 120 of 129 (93 %). The nine that
survive, and why that is accepted:

- `fsync` of a file or folder replaced by "do nothing", and the Windows
  "cannot open a folder" branch of the folder sync: no test can see
  durability without pulling the power.
- The `.`/`..` check in `RelPath`: those names also end in a dot, which a
  later rule rejects, so the mutant changes only the error message.
- `flush` of the hashing writer: `read_object` never flushes its output.
- Three error classifications that need the OS to return a rare error
  (a lock error other than "would block", a marker that appears between
  check and rename, an object that exists but cannot be opened) and the
  move of an object that fails its check right after being written.
  Covering them needs a file system that fails with chosen error kinds;
  that test helper is worth adding when restore is written.

Second run (17.11.2026), on the code added for rules, placeholders and the
scan only (`cargo mutants --in-diff`): of 252 working mutants, 239 make a
test fail and 7 make the tests hang: 246 of 252 (97.6 %). The six that
survive:

- The three ways to flip "a file vanished while its folder was being
  listed" in `StdFs::list_save_dir`: the test would have to delete a file
  between two system calls.
- Two steps of the `*` backtracking in `glob.rs` changed to stay one
  character behind: the next round of the loop catches up, so the result
  is the same (equivalent mutants).
- The `.`/`..` check in `name_problem`, as above.

Third run (17.11.2026), on the code added for restore only (`--in-diff`):
157 mutants, 25 of them do not compile. Of the 132 working ones, 113 made
a test fail and 5 made the tests hang (a restore that is always refused
sends the crash loops to their limit; the crash tests now try a plain
restore first and fail fast). 14 survived. Tests were added for 13 of them
(a journal under another restore's name, a file that cannot be looked at,
a name the computer's rule joins but the disk keeps apart, a rollback that
cannot remove a folder, a stranger's file in a work folder, a file next to
a skipped folder, an empty folder the user already had); a second run over
those functions, and the last one applied by hand, showed them caught:
131 of 132. The one that survives:

- `live_of` in `restore/work.rs` replaced by an empty path: it only
  chooses which folders get synced after the swap. No test can see
  durability without pulling the power (as with `fsync` above).
