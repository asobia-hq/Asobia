# The index database (`asobia.db`)

Asobia keeps its library, playtime and an index of the snapshot vault in
one SQLite file. The vault is the source of truth for saves; the database
is an index next to it. This document says what the database holds, what
it never holds, how it is shaped, and how it survives crashes, upgrades
and being deleted.

Code: `crates/asobia-store` (start at `src/lib.rs`). The vault:
`vault-format.md`. Save rules: `save-paths.md`.

## What it holds

| Data | Table | Where it really comes from |
|---|---|---|
| games (library cards) | `game`, `game_ext_id` | the library: providers and the user |
| copies of a game in a store | `game_copy` | provider scans |
| store accounts on this computer | `account` | provider scans |
| the save rules of each game | `save_config`, `save_rule` | the user, the ludusavi match |
| an index of snapshots | `snapshot` | the vault: one row per manifest |
| play sessions | `play_session` | the launch pipeline and the guard |
| playtime imported from a store | `playtime_import` | provider play time reports |
| restores that ran (for undo) | `restore_op` | the restore command |
| settings | `setting` | the user |
| facts about the file itself | `meta` | the store |

## What it never holds

- **Save file content or a list of saved files.** Those live only in the
  vault. A snapshot row is a summary of its manifest (counts, sizes,
  flags), never its entries. A per-file cache (`snapshot_file` in the
  plan) can come later as a pure cache.
- **The device id.** It stays in `device.json` next to the database, so
  deleting the database does not turn this computer into a new device
  (the vault's quarantine counts devices; see `retention-and-gc.md`).
- **Absolute paths in save rules or snapshots.** Save rules are stored in
  placeholder form (`<winAppData>/Game`) and checked by the save engine's
  parser before they are written; snapshot rows hold the manifest's file
  name, which is relative to the vault. The only absolute paths in the
  database are those a provider reports for a copy (its install folder,
  its store library, `<root>` and `<base>`): they are needed to launch the
  game and are replaced by every scan. The database is local data and is
  never synced, exported or put into the vault.
- **Secrets.** No passwords, tokens or keys. Account names are personal
  data and are kept only because the window shows them.
- **Anything another program owns.** Nothing in the database is written
  back to a store's files.

## Invariants

1. **The vault wins.** When the snapshot index and the vault disagree, the
   vault is right and the index is changed to match (see "Rebuild").
2. **Rebuildable.** Deleting `asobia.db` (and its `-wal` and `-shm` files)
   loses no saves. Opening the store creates an empty database; a rebuild
   from the vault brings back every snapshot row and a game row for every
   game that has a snapshot. See "What a deleted database loses".
3. **Stable ids.** A game's id is its vault game key (`steam-1245620`,
   `local-<uuid>`), the same key the vault uses, so a rebuild gives every
   game the id it had. A snapshot's id is its manifest id. A session's id
   is a UUIDv7 that manifests point at (`session`). Accounts and copies are
   identified by what the store calls them: `(provider, account id)` and
   `(provider, account or none, external id)`; a rescan finds the same
   row again. A copy also has a number (`game_copy.id`) that sessions
   point at; it is kept for as long as the copy's row exists, and a copy
   that disappears from a scan keeps its row (marked `removed_at`).
4. **One vault per index.** `meta.vault_id` names the vault the snapshot
   rows describe. Syncing with a different vault replaces every snapshot
   row.
5. **Only whole transactions.** Every write runs in one transaction; a
   crash leaves the database as it was before or after a write, never in
   between.
6. **Foreign keys are on** on every connection. A snapshot row cannot exist
   without its game row, and a game with snapshot rows cannot be deleted
   (its snapshots are still in the vault).
7. **Write order (from the vault format).** Objects, then the manifest,
   then the database row. A crash between the manifest and the row leaves
   a manifest without a row; the next sync adds it.
8. **Time is UTC.** Every time is stored as whole nanoseconds since
   1970-01-01 UTC (`INTEGER`), the same precision a manifest's
   `created_at` has, so a rebuilt row is equal to the original. Columns
   that hold a time end in `_at`.

## Schema version 1

Every table is `STRICT`. Flags are `0` or `1`, checked. Enum values are
the `snake_case` words the contract types use in JSON.

```text
meta(key PRIMARY KEY, value)
  vault_id     the vault the snapshot index mirrors
  created_by   the Asobia version that created the file

game(key PRIMARY KEY,                 -- the vault game key
     title, sort_title, title_by_user, favorite, hidden, added_at)
game_ext_id(game_key -> game, namespace, value)
     PRIMARY KEY (game_key, namespace)  -- "steam" = "1245620"

account(provider, external_id, display_name, most_recent, has_local_data,
        store_user_ids_json, first_seen_at, last_seen_at)
     PRIMARY KEY (provider, external_id)

game_copy(id INTEGER PRIMARY KEY, game_key -> game,
          provider, account, external_id,           -- (provider, account) -> account
          title, kind, install_state, library_dir, install_dir,
          size_bytes, build, save_root, save_base, store_game_id,
          local_assets_json, store_cloud, anti_cheat, parent_external_id,
          first_seen_at, last_seen_at, removed_at)
     UNIQUE (provider, ifnull(account, ''), external_id)

save_config(game_key PRIMARY KEY -> game, ludusavi_entry, ludusavi_confirmed, updated_at)
save_rule(game_key -> save_config, kind (rule | exclusion), position, text)
     PRIMARY KEY (game_key, kind, position)

snapshot(id PRIMARY KEY,               -- the manifest id
         game_key -> game, file_name, device, created_at, kind,
         session, parent, label, complete, file_count, bytes,
         failed_count, pinned, context_json, verified_at)
     UNIQUE (game_key, file_name)

play_session(id PRIMARY KEY, game_key -> game, copy_id -> game_copy,
             origin (asobia | outside), started_at, last_seen_at,
             ended_at, played_s, end_reason)
     at most one open session (ended_at NULL) per game

playtime_import(provider, account, external_id, seconds, last_played_at, imported_at)
     PRIMARY KEY (provider, account, external_id); (provider, account) -> account

restore_op(pre_restore PRIMARY KEY, game_key -> game, target, state, at)

setting(key PRIMARY KEY, value_json, updated_at)
```

What deleting a row does:

| Deleted | Effect |
|---|---|
| a game with snapshot rows | refused (`store.game_has_snapshots`) |
| a game without snapshot rows | its ext ids, copies, save rules, sessions and restore records go too |
| a copy | sessions keep their row, `copy_id` becomes empty |
| an account that a copy uses | refused; its playtime imports go with it otherwise |

Some columns of the plan's sketch are left out until code needs them:
`provider` (health and scan times), `dedupe_key`, covers and metadata,
`snapshot_file`, `launch_journal`, `activity`. They come with migrations.

`snapshot.session` and `snapshot.parent` are plain ids, not foreign keys:
a manifest may name a session of another device, or a parent that
retention dropped. `restore_op.target` and `restore_op.pre_restore` are
plain ids for the same reason.

Copies are written field by field, not as one JSON blob, so that a change
of the contract types in `asobia-api` cannot make old rows unreadable.
Only the list of local pictures and the store user ids are JSON (their
order and shape are the contract's own).

Playtime shown for a game is `max(own, imported)`, never the sum (plan,
section 8.4): the store counts the same launches we do. `own` is the sum
of `played_s` of the game's sessions; `imported` is the sum over the
accounts of the store's own count for the game's copies.

## What a deleted database loses

A rebuild brings back, from the vault alone:

- every snapshot row (from the manifests) and its pin (from `pins/`);
- a game row for each game that has a snapshot: its key, its title and
  external ids as the newest manifest of that game names them.

It cannot bring back:

| Lost | Comes back how |
|---|---|
| games without snapshots | the next provider scan (manual games: added again by hand) |
| titles the user changed, favourites, hidden games | not at all |
| copies and accounts | the next provider scan |
| save rules the user wrote, the confirmed ludusavi match | not at all (manual rules are re-entered) |
| play sessions, own playtime | not at all; the store's imported playtime comes back with the next scan |
| restore records: what `undo` takes back | not at all; any snapshot can still be restored by name |
| `verified_at` of snapshots | the next snapshot check |
| settings | not at all (defaults) |

The device id is not in the database and is not lost.

## Rebuild and sync from the vault

One function does both the rebuild after a lost database and the check at
start-up (`VaultIndex::read` then `Writer::sync_snapshot_index`):

1. Read every manifest of the vault (`Vault::list_manifests`,
   `Vault::read_manifest`) and every pin (`Vault::pinned_snapshots`).
   A manifest that cannot be read or fails its check is reported and not
   indexed; it stays in the vault untouched.
2. In one write transaction:
   1. if `meta.vault_id` names another vault, drop all snapshot rows;
   2. add a game row for each game key that has none (title and external
      ids from its newest manifest); existing game rows keep their title
      and get missing external ids;
   3. add a row for each manifest without one, update rows whose manifest
      or pin changed (`verified_at` is kept), and delete rows whose
      manifest is gone;
   4. set `meta.vault_id`.

A snapshot taken normally is indexed with the same code (`record_snapshot`
turns the manifest into the same row), so a rebuild produces exactly the
rows the normal path wrote. A test checks that.

Reading the vault happens on the caller's thread, writing on the writer
thread; the vault does not need to be `Send`.

The store depends on `asobia-saves` for this: the snapshot index is a
projection of the manifest, and keeping the projection next to the schema
means the normal path and the rebuild cannot drift apart. The save engine
does not know about the database.

## Concurrency

- **One writer.** A single thread owns the only read-write connection.
  Any thread sends it a closure (`Store::write`); the closure runs inside
  one `BEGIN IMMEDIATE` transaction, which commits if it returns `Ok` and
  rolls back if it returns an error or panics. A panic does not kill the
  writer thread.
- **A few readers.** `Store::read` borrows a read-only connection from a
  small pool (or opens one) and runs the closure inside one read
  transaction, so it sees a single consistent state. Readers never wait
  for the writer.
- **Settings of every connection:** `journal_mode=WAL` (kept in the file),
  `foreign_keys=ON`, `synchronous=NORMAL`, `busy_timeout` of 5 s (another
  process, such as the command line, may hold the write lock for a
  moment). Readers also set `query_only=ON`.
- `Store` is a cheap clone (`Arc`) and is `Send + Sync`. The calls block;
  an async caller wraps them in its blocking pool.
- Another process may open the same file: SQLite's own locks keep it
  correct, and `busy_timeout` makes the second writer wait instead of
  failing at once.

## Migrations

- **Forward only.** Each migration is a numbered SQL file in
  `crates/asobia-store/migrations/` (`0001_initial.sql`), compiled into the
  binary. A migration that shipped is never edited; a test pins the hash
  of each one.
- **Version in `PRAGMA user_version`**, plus `PRAGMA application_id` =
  `0x41534F42` ("ASOB"), so a file that is not ours is refused instead of
  being "migrated".
- On open: a file whose version is newer than the code knows is refused
  (`store.newer_schema`); nothing is changed. A file with version 0 must
  be empty.
- **Before migrating a non-empty file**, a copy is made next to it with
  `VACUUM INTO`: `asobia.db.v<old>-<UTC time>.bak`. Copies are kept; they
  are small and migrations are rare.
- Each migration runs in its own `BEGIN IMMEDIATE` transaction together
  with the new `user_version`, after checking again that the version is
  still the one it starts from (another process may have migrated
  meanwhile). A failing migration leaves the file at the previous version.
- **Old files must keep working:** `migrations/fixtures/v<N>.sql` holds
  data in the shape of version N. A test builds each one with migrations
  1..N, opens it with the current code, and checks that it migrates and
  passes the integrity and foreign key checks. A new migration N+1 comes
  with a fixture `v<N+1>.sql`; a test fails if a version has no fixture.

## Crash safety

- WAL with `synchronous=NORMAL`: a process crash loses nothing that was
  committed. A power cut can lose the last few committed transactions, but
  never leaves a half-written one or a corrupt file. That is acceptable
  because the database is an index: the vault writes with `fsync` and is
  ahead of the index, and the sync at start-up adds what the index missed.
- A crash during a migration leaves the previous version (one
  transaction per migration), plus the copy made before migrating.
- A test kills a child process in the middle of a stream of large write
  transactions and checks, after reopening, that the file passes
  `integrity_check` and `foreign_key_check` and that every transaction is
  either fully there or not at all.
- Sessions survive the daemon dying: the open session has `last_seen_at`
  (heartbeat); at start the open sessions are closed at that time
  (`close_open_sessions`).

## Size

Rough upper bounds for one user, not measured:

| Rows | Count | Size |
|---|---|---|
| games, copies | a few thousand | under 2 MB |
| snapshots | retention keeps about 30 per game, so tens of thousands | about 10 MB |
| sessions | a few per day for years | under 5 MB |

A database of tens of MB is expected at the high end; the WAL file is
checkpointed by SQLite automatically at 1000 pages.

## Importing the command line's files

Before the database existed, the command line kept `games.json` (titles
and save rules) and `restores.json` (restores that ran) in the data
folder (`docs/cli.md`). `CliData::read` reads both, and
`Writer::import_cli_data` writes them into the database:

- each game becomes a game row if it has none (its title counts as typed
  by the user), and its rules and exclusions replace the game's save
  rules;
- each restore record of this vault becomes a `restore_op` row; records of
  other vaults, and of games without a row, are counted and skipped (sync
  the snapshot index first, so the games of the vault exist).

The files are not changed or deleted; the import can run again and gives
the same result. `device.json` stays where it is (see "What it never
holds").

## Error codes

Errors leave the store as `StoreError`, with a stable key and a number in
the 11xx range (1xxx is the core): `store.sqlite` 1101, `store.newer_schema`
1102, `store.not_asobia` 1103, `store.migration` 1104, `store.backup` 1105,
`store.setup` 1106, `store.not_found` 1107, `store.invalid` 1108,
`store.bad_row` 1109, `store.game_has_snapshots` 1110,
`store.writer_gone` 1111, `store.writer_panicked` 1112, `store.io` 1113,
`store.vault` 1114. Messages never contain a path.
