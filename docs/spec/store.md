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
   rows describe. The first recorded snapshot or sync sets it;
   `record_snapshot` refuses a snapshot of another vault
   (`store.other_vault`), and syncing with another vault replaces every
   snapshot row.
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
   that hold a time end in `_at`. That covers the years 1677 to 2262; a
   manifest outside them is reported and not indexed.
9. **One bad item never blocks the rest.** A sync and an import handle each
   manifest or game on its own (a savepoint each): one the store cannot
   keep is reported and skipped, and everything else goes in.

## Opening a file

`Store::open` touches nothing before it knows the file is an Asobia
database, or empty:

1. Open the connection and set the per-connection settings (none of them
   is written to the file).
2. In one read transaction, read `user_version`, `application_id` and the
   number of schema objects. One transaction, so a file another process is
   creating right now is seen before or after its migration, never
   halfway.
3. Decide:

   | The file | Result |
   |---|---|
   | version 0, no schema objects, application id 0 or ours (new, or zero bytes) | ours: it is created |
   | version 0 with tables, or another application id | `store.not_asobia`, file unchanged |
   | version above 0 with another application id | `store.not_asobia`, file unchanged |
   | not SQLite at all (SQLite says "not a database": a text file, a broken header) | `store.not_asobia`, file unchanged |
   | ours, newer than this build | `store.newer_schema`, file unchanged |
   | ours, damaged behind a good header | `store.sqlite` (whatever SQLite says) |

4. Only then turn on WAL, copy the file if it must be migrated, and
   migrate.

While another process holds the file (it is creating or migrating it),
the busy errors of steps 1 to 4 are retried with growing pauses (5 ms up
to 200 ms) until 5 s have passed. Each try can itself wait inside SQLite
for up to the busy timeout (also 5 s) on one statement before it fails,
so in the worst case opening gives up after about 10 s, not 5. Several
processes opening a new file at once all succeed, and exactly one of them
migrates it.

Every open also gives the file its instance id (`meta.instance_id`, a
UUIDv7, made once per file) if it has none, and deletes draft copies a
crashed migration left behind (`<db>.v<N>-<uuid>.bak-draft`) once they are
more than an hour old; the age comes from the UUIDv7 in the name. A
younger draft may belong to another process migrating right now.

## Schema version 1

Every table is `STRICT`. Flags are `0` or `1`, checked. Enum values are
the `snake_case` words the contract types use in JSON.

```text
meta(key PRIMARY KEY, value)
  vault_id             the vault the snapshot index mirrors
  created_by           the Asobia version that created the file
  snapshot_generation  the number of the last write to the snapshot index
  instance_id          made once per file; ties index generations to it

game(key PRIMARY KEY,                 -- the vault game key
     title, sort_title, title_by_user, favorite, hidden, added_at)
game_ext_id(game_key -> game, namespace, value)
     PRIMARY KEY (game_key, namespace)  -- "steam" = "1245620"

account(provider, external_id, display_name, most_recent, has_local_data,
        avatar, store_user_ids_json, first_seen_at, last_seen_at)
     PRIMARY KEY (provider, external_id)
     avatar: the account's picture the store keeps (a path the window loads),
     NULL for none; personal data like display_name

game_copy(id INTEGER PRIMARY KEY, game_key -> game,
          provider, account, external_id,           -- (provider, account) -> account
          title, kind, install_state, library_dir, install_dir,
          size_bytes, build, save_root, save_base, store_game_id,
          local_assets_json, store_cloud, anti_cheat, parent_external_id,
          first_seen_at, last_seen_at, removed_at,
          remote_assets_json,             -- schema 5
          store_page_json)                -- schema 6
     UNIQUE (provider, ifnull(account, ''), external_id)

save_config(game_key PRIMARY KEY -> game, ludusavi_entry, ludusavi_confirmed, updated_at)
save_rule(game_key -> save_config, kind (rule | exclusion), position, text)
     PRIMARY KEY (game_key, kind, position)

snapshot(id PRIMARY KEY,               -- the manifest id
         game_key -> game, file_name, device, created_at, kind,
         session, parent, label, complete, file_count, bytes,
         failed_count, pinned, context_json,
         verified_at, unreadable_at,   -- database only
         recorded_gen)                 -- which write last touched the row
     UNIQUE (game_key, file_name)
snapshot_tombstone(id PRIMARY KEY, forgotten_gen)
     -- rows forgotten at that generation; see "Rebuild and sync"

play_session(id PRIMARY KEY, game_key -> game, copy_id -> game_copy,
             origin (asobia | outside), started_at, last_seen_at,
             ended_at, played_s, end_reason)
     at most one open session (ended_at NULL) per game

playtime_import(provider, account, external_id, copy_id -> game_copy,
                seconds, last_played_at, imported_at)
     PRIMARY KEY (provider, account, external_id); (provider, account) -> account

restore_op(pre_restore PRIMARY KEY, game_key -> game, target, state, at)

setting(key PRIMARY KEY, value_json, updated_at)
```

`setting` holds the user's settings of the allowlist in
`asobia_rpc::methods::settings` (`ui.theme`, `trailers.download`, ...; the
daemon writes only values that fit their key, `docs/spec/ipc.md`,
"Settings") and the daemon's own `accounts.key_secret`.

What deleting a row does:

| Deleted | Effect |
|---|---|
| a game with snapshot rows | refused (`store.game_has_snapshots`) |
| a game without snapshot rows | its ext ids, copies, save rules, sessions and restore records go too |
| a copy | sessions keep their row, `copy_id` becomes empty; its store playtime counts go |
| an account that a copy uses | refused (`store.account_in_use`); its playtime counts go with it otherwise |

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

## Schema version 2

One change: `account` grows `avatar`, the path of the account's picture in
the store's own local cache (Steam's `config/avatarcache`), checked like a
cover before the window gets it. Everything else is as in version 1.

## Schema version 3

One change: `game` grows the flag `no_save` (0 or 1, default 0), the
user's word that a game keeps no saves (`game.set_no_saves`, protocol
1.6): the daemon keeps it with the game's row, because it is a fact about
the game's saves that must also hold for games the games file never names
(Steam's), and scans rewrite the games file, not the database. It is the
same place the `hidden` flag lives. Everything else is as in version 2.

## Schema version 4

One change: `account` grows `in_login_list` (0, 1 or NULL): whether the
store's own list of accounts that signed in on this computer (Steam:
`config/loginusers.vdf`) names the account. NULL is "not known": the list
could not be read, or the row is from before this version until the next
scan. A scan that does not know it keeps the stored value instead of
overwriting it. Everything else is as in version 3.

**Gone accounts.** An account with `in_login_list = 0` was deleted from
the computer, although Steam leaves its `userdata/<id>` folder. The
library does not count what it played: `Reader::playtime_counting` adds
the store counts of the accounts it is told to, and the daemon leaves out
the gone accounts and the ones the user hid (`library.hidden_accounts`).
Nothing is deleted: the account row, its `playtime_import` rows, its
saves and copies stay, and the account counts again when a scan finds it
in the list. (`Reader::playtime` still counts every account.)

## Schema version 5

One change: `game_copy` grows `remote_assets_json` (a JSON array, `'[]'` by
default): the pictures a store publishes at an address for the copy, as the
provider said them in its last scan (`providers.md`, "Remote assets").
Only addresses are kept, never pictures; the daemon downloads them under
the provider's `media_hosts` and keeps the files in its cache folder. A scan
overwrites the column, so a picture the store drops is dropped here at the
next scan. Everything else is as in version 4.

**Going back to an older daemon.** An older daemon refuses a database of a
newer version (`store.newer_schema`), by design: it would not know the new column.
The index can be thrown away and rebuilt from the vault (`rebuild.rs`), so
the way back is to delete `asobia.db` (the copy made before migrating,
`asobia.db.v4-*.bak`, is next to it) and let the older daemon scan again. The
vault, with the snapshots, is untouched either way.

## Schema version 6

One change: `game_copy` grows `store_page_json` (a JSON object, `NULL` for a
copy with none): where the store's public page of the copy's game is found,
as the provider said it in its last scan (`providers.md`, "Store page"). For
Epic that is `{namespace, item_id?, app_name?}` from the install manifest.
The daemon keeps only plain keys (`trust.rs`), and a value it cannot read
back is no store page, not a copy that cannot be read. A scan overwrites the
column. Everything else is as in version 5; going back to an older daemon is
as for version 5 (the copy made before migrating is `asobia.db.v5-*.bak`).

## Sessions and playtime

- A session is opened once per id (`store.duplicate` for an id that was
  used) and a game has at most one open session.
- Times only move forward. A heartbeat or an end with an earlier time
  than the last heartbeat (the clock was set back: an NTP fix, a dead
  CMOS battery) keeps the later time; `ended_at` is never before
  `last_seen_at`.
- An end before the session's start means the start and the heartbeats
  came from a clock that was ahead (the clock was fixed while the game
  ran). Those times are wrong, so the session becomes a zero-length one
  at the end time: start, last heartbeat and end all at the end time, and
  it counts **0 seconds**. No future time is left behind to show as "last
  played"; the time played in that session is lost, which is the price
  of not trusting a clock that was wrong.
- `played_s` never shrinks, and one session counts at most 31 days
  (`MAX_SESSION_SECONDS`). A bigger value is a bug or a broken clock; it
  is capped, so that one session cannot swamp a game's playtime.
- Playtime shown for a game is `max(own, imported)`, never the sum (plan,
  section 8.4): the store counts the same launches we do. `own` is the sum
  of `played_s` of the game's sessions; `imported` is the sum of the
  store's counts that belong to the game's copies. Both sums saturate
  instead of failing.
- Each store count belongs to **one copy row**: the account's own copy of
  the app if there is one, otherwise the copy without an account (a Steam
  install). So an app attached to two cards (a copy moved by the user,
  plus a rescan) is counted on one card only. A count for an app without a
  copy row is refused (`store.not_found`): scan first.

## What a deleted database loses

A rebuild brings back, from the vault alone:

- every snapshot row (from the manifests) and its pin (from `pins/`);
- a game row for each game that has a snapshot: its key, and its title and
  external ids as the newest manifest of that game names them (the key as
  the title if the manifest's is empty).

It cannot bring back:

| Lost | Comes back how |
|---|---|
| games without snapshots | the next provider scan (manual games: added again by hand) |
| when a game was added (`added_at` becomes the rebuild time) | not at all |
| titles the user changed, favourites, hidden games | not at all |
| the "no saves" choice (`no_save`) | not at all: copies are made again, the safe side |
| copies, their numbers and when they were first seen; accounts | the next provider scan (with new copy numbers) |
| which copy a session was played on | not at all |
| save rules the user wrote, the ludusavi match and its confirmation | not at all (manual rules are re-entered, the match is made again) |
| play sessions, own playtime | not at all; the store's imported playtime comes back with the next scan |
| restore records: what `undo` takes back | not at all; any snapshot can still be restored by name |
| `verified_at` and `unreadable_at` of snapshots | the next snapshot check, the next sync |
| settings | not at all (defaults) |
| `meta.created_by` | set again to the version that rebuilt it |
| `meta.instance_id`, the generation counter and tombstones | a new file gets a new instance id; a generation taken from the old file is refused (`store.other_database`), tombstones are not needed (no sync of the old file can be running) |

The device id is not in the database and is not lost.

## Rebuild and sync from the vault

One function does both the rebuild after a lost database and the check at
start-up (`Store::sync_with_vault`, which runs the three steps below):

1. **Remember where the index is:** `Reader::snapshot_generation`. Every
   write to a snapshot row (record, pin, sync) stamps the row with a new
   generation number.
2. **Read the vault** on the caller's thread, outside any write lock
   (`VaultIndex::read`): every manifest (`Vault::list_manifests`,
   `Vault::read_manifest`) and every game's pins
   (`Vault::pinned_snapshots`). Per manifest:

   | Found | Then |
   |---|---|
   | read and checked | a row for it |
   | gone between listing and reading | as if never listed |
   | there, but unreadable (locked by another program, damaged, fails its check) | reported; its row is **kept** with its `verified_at`, and `unreadable_at` is set |
   | its game's pins cannot be read | the same, for every manifest of that game |
   | a time outside 1677 to 2262 | reported, not indexed |
   | the same snapshot id as another manifest | the older one (then the smaller file name) is indexed, the other reported; the choice is the same on every sync |

3. **Write**, in one transaction (`Writer::sync_snapshot_index`):
   1. if `meta.vault_id` names another vault, drop all snapshot rows and
      tombstones;
   2. add a game row for each game key that has none (title and external
      ids from its newest manifest); existing game rows keep their title
      and get missing external ids. A game the store refuses (an external
      id with an empty namespace: `store.bad_external_id`) is skipped, and
      each of its snapshots is reported as `GameNotStored` with that key;
   3. add a row for each manifest without one, and update rows whose
      manifest or pin changed (`verified_at` is kept, `unreadable_at`
      cleared). A row the index refuses is reported and skipped;
   4. delete rows whose manifest is gone, keep (and mark) rows whose
      manifest is unreadable;
   5. **never touch a row with a generation newer than step 1**: it was
      written while the vault was being read and knows more than the
      reading;
   6. **never add back a row forgotten after step 1**: forgetting a row
      (`forget_snapshot`, also by a sync) leaves a tombstone with a new
      generation, and a row whose tombstone is newer than the sync's
      reading is not added (`kept_forgotten`). A row whose tombstone is
      older is added again: its manifest really is in the vault (moved
      back from the quarantine), and the tombstone goes;
   7. set `meta.vault_id`.

A generation belongs to one database file: it carries the file's
`instance_id`, and a generation of another file is refused
(`store.other_database`), because numbers of two files do not compare.

**Pruning tombstones.** `Store::sync_with_vault` registers itself while
it runs, and the same write transaction deletes the tombstones up to the
generation the oldest sync of this process still running started from;
with no other sync running, up to its own start. A tombstone is therefore
kept exactly as long as some running sync of this process could need it.
A sync of another process on the same file is not known; in that rare
case its stale reading can add a forgotten row back once, and the next
sync removes it (the manifest is gone).

A snapshot taken normally is indexed with the same code (`record_snapshot`
turns the manifest into the same row), so a rebuild produces exactly the
rows the normal path wrote. A test checks that.

The store depends on `asobia-saves` for this: the snapshot index is a
projection of the manifest, and keeping the projection next to the schema
means the normal path and the rebuild cannot drift apart. The save engine
does not know about the database.

## Concurrency

- **One writer.** A single thread owns the only read-write connection.
  Any thread sends it a closure (`Store::write`); the closure runs inside
  one `BEGIN IMMEDIATE` transaction, which commits if it returns `Ok` and
  rolls back if it returns an error or panics. A panic does not kill the
  writer thread. `Store::write` called from inside a write closure fails
  with `store.nested_write` instead of waiting for itself.
- **A few readers.** `Store::read` borrows a read-only connection from a
  small pool (or opens one) and runs the closure inside one read
  transaction, so it sees a single consistent state. Readers never wait
  for the writer.
- **Settings of every connection:** `foreign_keys=ON`,
  `synchronous=NORMAL`, `busy_timeout` of 5 s (another process, such as
  the command line, may hold the write lock for a moment). Readers also
  set `query_only=ON`. `journal_mode=WAL` is kept in the file and set
  once the file is known to be ours.
- `Store` is a cheap clone (`Arc`) and is `Send + Sync`. The calls block;
  an async caller wraps them in its blocking pool.
- `Store::close` closes the file for every clone (the write in progress
  finishes first); later calls fail with `store.closed`. Dropping the last
  clone does the same.
- Another process may open the same file: SQLite's own locks keep it
  correct, and `busy_timeout` makes the second writer wait instead of
  failing at once.

## Migrations

- **Forward only.** Each migration is a numbered SQL file in
  `crates/asobia-store/migrations/` (`0001_initial.sql`), compiled into the
  binary. A migration that shipped is never edited; a test pins the hash
  of each one. (Migration 1 has not shipped yet; until the first release
  it may still change, and its pin with it.)
- **Version in `PRAGMA user_version`**, plus `PRAGMA application_id` =
  `0x41534F42` ("ASOB"), so a file that is not ours is refused instead of
  being "migrated" (see "Opening a file").
- **Before migrating a non-empty file**, a copy is made next to it with
  `VACUUM INTO`, first under a draft name (`...bak-draft`), renamed to
  `asobia.db.v<old>-<UTC time to the nanosecond>Z.bak` when complete. The
  names sort by age; the newest 3 copies of each old version are kept and
  older ones deleted (best effort). A draft left by a crash is deleted by
  a later open once it is an hour old (see "Opening a file").
- Each migration runs in its own `BEGIN IMMEDIATE` transaction together
  with the new `user_version`, after checking again that the version is
  still the one it starts from (another process may have migrated
  meanwhile; then the step is skipped). A failing migration leaves the
  file at the previous version.
- **A migration that rebuilds a table** (create the new table, copy, drop
  the old one, rename: SQLite's way to change a column) is marked
  `rebuilds_tables`. It runs with foreign keys off (set outside the
  transaction, where SQLite allows it), so dropping the old table cannot
  cascade into its children; inside the transaction,
  `PRAGMA foreign_key_check` runs before and after the migration, and if
  the migration added a violation (more broken rows for a child and
  parent table than before), it rolls back (`store.migration_broke_keys`).
  Rows that were already broken (an old bug) do not block it. Foreign keys are
  switched back on whatever happened.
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
  (`close_open_sessions`). A caller that knows no launch of one game runs
  (it holds that game's launch lock, `docs/spec/launch.md`) closes only
  that game's open sessions (`close_open_sessions_of_game`), so games
  launched by another process stay open.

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
`Writer::import_cli_data` writes them into the database. Sync the
snapshot index first, so the games of the vault exist.

The import only adds what the database lacks, so it can run at every
start without undoing anything done in the app:

- a game gets a row only if it has none (its title counts as typed by the
  user; an empty title becomes the game key);
- its rules and exclusions are taken only if the game has no save rules
  yet: rules edited in the app are never overwritten;
- a restore record of this vault is added if missing, or moved forward
  from `started` to `done` or `failed`, never back; records of other
  vaults, and of games without a row, are counted and skipped;
- a game the store refuses (a rule the save engine does not accept) is
  skipped as a whole and named in the report by its key only; a restore
  record the store refuses (a time after 2262) is skipped and named by
  its undo snapshot id, and the rest goes on.

Errors and reports never quote the files' values (a rule or a key there
can hold a folder with the user's name): a file that cannot be read gives
only the line and column.

The files are not changed or deleted. `device.json` stays where it is
(see "What it never holds").

## Error codes

Errors leave the store as `StoreError`, with a stable key and a number in
the 11xx range (1xxx is the core). Messages never contain a path. A test
checks this table against the code.

| Code | Key | When |
|---|---|---|
| 1101 | `store.sqlite` | SQLite failed (full disk, a broken file) |
| 1102 | `store.newer_schema` | the file was made by a newer Asobia |
| 1103 | `store.not_asobia` | the file is not an Asobia database |
| 1104 | `store.migration` | a migration failed; the file keeps its version |
| 1105 | `store.backup` | the copy before migrating could not be made |
| 1106 | `store.setup` | the file cannot be opened or set up |
| 1107 | `store.not_found` | the row a call names does not exist |
| 1108 | `store.invalid` | a value breaks a rule of the store |
| 1109 | `store.bad_row` | a row does not read back as its type |
| 1110 | `store.game_has_snapshots` | deleting a game whose snapshots are in the vault |
| 1111 | `store.writer_gone` | the writer thread stopped unexpectedly |
| 1112 | `store.writer_panicked` | a write closure panicked and was rolled back |
| 1113 | `store.io` | reading a file next to the database failed |
| 1114 | `store.vault` | the vault could not be listed at all |
| 1115 | `store.nested_write` | `Store::write` from inside a write closure |
| 1116 | `store.closed` | the store was closed |
| 1117 | `store.account_in_use` | deleting an account that copies belong to |
| 1118 | `store.duplicate` | a session id that was already used |
| 1119 | `store.other_vault` | recording a snapshot of another vault |
| 1120 | `store.migration_broke_keys` | a table rebuild would break foreign keys |
| 1121 | `store.other_database` | an index generation from another database file |
| 1122 | `store.bad_external_id` | an external id with an empty namespace |

