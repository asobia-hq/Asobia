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
| 3 | A restore starts only after a complete `pre_restore` snapshot. | planned (restore) |
| 4 | After a restore, the files on disk equal the snapshot manifest byte for byte. | planned (restore) |
| 5 | After "undo restore", the files equal the state before the restore. | planned (restore) |
| 6 | A crash at any point leaves either the old or the new state, and the vault stays readable. | `crash_tests::*` (create, snapshot, snapshot of a scan, export), `crash_tests::shrinking::*` (garbage collection, rescue from the quarantine, retention) |
| 7 | Garbage collection never deletes an object referenced by a manifest, and never deletes anything without the quarantine. | `gc::tests::*` (among them `a_snapshot_written_right_before_gc_keeps_its_objects`, `a_manifest_added_during_gc_keeps_its_objects`, `an_unreadable_manifest_stops_gc_before_anything_moves`), `vault::trash::tests::an_object_still_needed_is_never_deleted`, `crash_tests::shrinking::a_crash_during_gc_never_loses_an_object_in_use`, `crash_tests::shrinking::a_crash_while_rescuing_never_loses_the_rescued_objects`; no snapshot can be written during GC: the `compile_fail` doc test on `Vault::collect_garbage` |
| 8 | Retention never touches pinned snapshots, recent `pre_restore` snapshots or the only snapshot of a game. | `retention::tests::retention_keeps_what_it_promises` (proptest, also the policy's counts), `retention::tests::retention_is_idempotent` (proptest), `retention::tests::a_game_with_an_unreadable_manifest_is_skipped`, `crash_tests::shrinking::a_crash_during_retention_never_drops_a_kept_snapshot` |
| 9 | No operation writes outside the resolved save roots and the vault (and the export folder the user picked). | `names::tests::accepted_paths_stay_inside_the_base` (proptest), `placeholders::tests::folder_rule_folder_round_trips` (proptest), `export::tests::*` |
| 10 | An incomplete snapshot is always marked incomplete. | `writer::tests::a_skipped_failure_makes_it_incomplete`, `writer::tests::a_failed_add_makes_it_incomplete`, `manifest::tests::complete_with_a_failed_file_is_rejected`, `capture::tests::*` (busy, changing, vanished files) |
| 11 | The database can be rebuilt from the vault without losing snapshots. | planned (reindex) |
| 12 | Nothing is ever written into a store client's folder. | the scan and the snapshot only read (invariant 1); restore planned |

Not numbered, but kept just as strictly:

- The vault never deletes a file it did not create. Only drafts named
  `<uuid>.part` are deleted (`vault::tests::a_users_tmp_folder_is_not_a_half_made_vault`,
  `vault::tests::only_draft_names_are_cleared_from_tmp`), plus pins on
  unpin and, after 7 days, object files and manifests in quarantine
  batches (`vault::trash::tests::emptying_leaves_foreign_files_and_folders_alone`,
  `gc::tests::foreign_files_in_objects_are_left_alone`).
- A snapshot never depends on the quarantine: storing content that sits
  only in the quarantine writes a fresh object
  (`gc::tests::content_stored_again_after_quarantine_is_not_lost`), and a
  manifest that comes back gets its objects back at the next garbage
  collection (`gc::tests::a_manifest_that_comes_back_gets_its_objects_back`).
- Retention leaves a game alone when it cannot read all of its manifests
  and pins (`retention::tests::a_game_with_an_unreadable_manifest_is_skipped`,
  `retention::tests::a_game_whose_pins_cannot_be_read_is_skipped`).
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
- Writing outside the vault never renames over an existing file
  (export; restore will follow the same rule).
- A damaged object never reaches a final file name outside the vault
  (`export::tests::a_damaged_object_never_reaches_its_final_name`).

## What "crash" means in the tests

The crash tests stop the vault after its N-th file system operation, for
every N, and then reopen the vault with the real file system. For garbage
collection and retention they also run the operation again with the real
file system and check that it ends exactly where one uninterrupted run
ends. This models
the process being killed. It does not model a power cut that reorders
writes inside the disk cache. For that the vault syncs every file before
renaming it and syncs the folder after the rename. On Windows the folder
sync is not possible through the standard library, so there a rename is
only as durable as NTFS makes it; a real folder flush is planned for
`asobia-platform`.

## Rules that follow from the invariants

- The vault only ever creates files. The only things it deletes are its
  own drafts, pins on unpin, and quarantine entries whose 7 days are over.
  Retention and garbage collection never delete on the spot: they move
  manifests and objects into `trash/`
  (`docs/spec/retention-and-gc.md`). The only things it replaces are
  damaged objects, by an intact copy of the same content (same hash), and
  labels (game passports, device names). An object found damaged right
  after writing is moved to `damaged/`, not deleted.
- Garbage collection and retention take `&mut Vault`, and a snapshot is
  written through a writer that borrows the vault, so neither can run
  while a snapshot is being written in the same process. Other processes
  are kept out by the vault lock.
- A file becomes visible under its final name only by a rename, after its
  content is complete and synced. Outside the vault (export, and later
  restore) the content is also checked against its hash before the rename.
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

Third run (17.11.2026), on the code added for retention, pins and garbage
collection only (`cargo mutants --in-diff`): of 118 working mutants, 111
make a test fail, 5 make the tests hang, and the last 2 are caught by
tests added after the run: 118 of 118. The hangs are real catches: the
crash loops wait for a run that empties the expired batch completely, and
a mutant that stops counting deletions or removing empty folders never
gets there. The two the run found:

- `unpin` treated every failure to delete the pin as "was not pinned"
  (`vault::pins::tests::a_pin_that_cannot_be_removed_is_reported`).
- Taking an object back from the quarantine also looked into folders in
  `trash/` that are not batches
  (`vault::trash::tests::nothing_is_taken_back_from_a_folder_that_is_not_a_batch`).

Tip: set `PROPTEST_MAX_SHRINK_ITERS=16` for mutation runs. A mutant that
breaks a property test otherwise spends minutes shrinking the failing
case.
