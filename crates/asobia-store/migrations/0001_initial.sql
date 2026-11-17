-- Schema version 1 of the Asobia index. See docs/spec/store.md.
--
-- Times are INTEGER nanoseconds since 1970-01-01 UTC, in columns ending in
-- `_at`. Flags are 0 or 1. Enum values are the snake_case words the
-- contract types use in JSON. A migration that shipped is never edited.

PRAGMA application_id = 1095978818; -- 0x41534F42, "ASOB"

-- Facts about the file itself: which vault the snapshot rows mirror, who
-- created the file.
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;

-- A library card. Its id is the vault's game key, so a rebuild from the
-- vault gives every game the id it had.
CREATE TABLE game (
    key           TEXT PRIMARY KEY CHECK (key <> ''),
    title         TEXT NOT NULL CHECK (title <> ''),
    sort_title    TEXT NOT NULL,
    title_by_user INTEGER NOT NULL DEFAULT 0 CHECK (title_by_user IN (0, 1)),
    favorite      INTEGER NOT NULL DEFAULT 0 CHECK (favorite IN (0, 1)),
    hidden        INTEGER NOT NULL DEFAULT 0 CHECK (hidden IN (0, 1)),
    added_at      INTEGER NOT NULL
) STRICT;

CREATE INDEX game_by_sort_title ON game (sort_title);

-- External ids of a game by namespace: "steam" = "1245620". The same map
-- a snapshot manifest carries as `game.ext`.
CREATE TABLE game_ext_id (
    game_key  TEXT NOT NULL REFERENCES game (key) ON DELETE CASCADE,
    namespace TEXT NOT NULL CHECK (namespace <> ''),
    value     TEXT NOT NULL,
    PRIMARY KEY (game_key, namespace)
) STRICT;

-- A store account seen on this computer.
CREATE TABLE account (
    provider            TEXT NOT NULL CHECK (provider <> ''),
    external_id         TEXT NOT NULL CHECK (external_id <> ''),
    display_name        TEXT,
    most_recent         INTEGER NOT NULL CHECK (most_recent IN (0, 1)),
    has_local_data      INTEGER NOT NULL CHECK (has_local_data IN (0, 1)),
    -- The values of <storeUserId>, as asobia-api's StoreUserId list.
    store_user_ids_json TEXT NOT NULL DEFAULT '[]',
    first_seen_at       INTEGER NOT NULL,
    last_seen_at        INTEGER NOT NULL,
    PRIMARY KEY (provider, external_id)
) STRICT;

-- One copy of a game in a store, as the provider's last scan saw it.
-- Columns follow asobia-api's CopyRecord field by field.
CREATE TABLE game_copy (
    id                 INTEGER PRIMARY KEY,
    game_key           TEXT NOT NULL REFERENCES game (key) ON DELETE CASCADE,
    provider           TEXT NOT NULL CHECK (provider <> ''),
    -- NULL: the store does not tie the copy to an account (Steam installs).
    account            TEXT CHECK (account IS NULL OR account <> ''),
    external_id        TEXT NOT NULL CHECK (external_id <> ''),
    title              TEXT,
    kind               TEXT NOT NULL,
    install_state      TEXT NOT NULL CHECK (install_state IN
                           ('installed', 'incomplete', 'not_installed', 'unavailable')),
    -- Absolute paths the provider reports; needed to launch, replaced by
    -- every scan. Set exactly when the copy has files on disk.
    library_dir        TEXT,
    install_dir        TEXT,
    size_bytes         INTEGER CHECK (size_bytes IS NULL OR size_bytes >= 0),
    build              TEXT,
    save_root          TEXT,
    save_base          TEXT,
    store_game_id      TEXT,
    local_assets_json  TEXT NOT NULL DEFAULT '[]',
    store_cloud        INTEGER CHECK (store_cloud IS NULL OR store_cloud IN (0, 1)),
    anti_cheat         INTEGER CHECK (anti_cheat IS NULL OR anti_cheat IN (0, 1)),
    parent_external_id TEXT,
    first_seen_at      INTEGER NOT NULL,
    last_seen_at       INTEGER NOT NULL,
    -- Set when a scan of the provider no longer reported the copy.
    removed_at         INTEGER,
    FOREIGN KEY (provider, account) REFERENCES account (provider, external_id),
    CHECK ((install_state IN ('installed', 'incomplete'))
           = (library_dir IS NOT NULL AND install_dir IS NOT NULL)),
    CHECK ((install_state IN ('installed', 'incomplete'))
           OR (size_bytes IS NULL AND build IS NULL))
) STRICT;

-- UNIQUE (provider, account, external_id) would let two rows with no
-- account through (NULLs are all distinct), hence the expression.
CREATE UNIQUE INDEX game_copy_identity ON game_copy (provider, ifnull(account, ''), external_id);
CREATE INDEX game_copy_by_game ON game_copy (game_key);

-- The save rules of a game: which ludusavi entry it matched, plus the
-- rules and exclusions in placeholder form (never absolute paths).
CREATE TABLE save_config (
    game_key           TEXT PRIMARY KEY REFERENCES game (key) ON DELETE CASCADE,
    ludusavi_entry     TEXT,
    ludusavi_confirmed INTEGER NOT NULL DEFAULT 0 CHECK (ludusavi_confirmed IN (0, 1)),
    updated_at         INTEGER NOT NULL
) STRICT;

CREATE TABLE save_rule (
    game_key TEXT NOT NULL REFERENCES save_config (game_key) ON DELETE CASCADE,
    kind     TEXT NOT NULL CHECK (kind IN ('rule', 'exclusion')),
    position INTEGER NOT NULL CHECK (position >= 0),
    text     TEXT NOT NULL CHECK (text <> ''),
    PRIMARY KEY (game_key, kind, position)
) STRICT;

-- The index of the vault: one row per snapshot manifest. A summary only;
-- the files are in the manifest. Everything but verified_at can be
-- rebuilt from the vault.
CREATE TABLE snapshot (
    id           TEXT PRIMARY KEY,
    -- RESTRICT: a game with snapshots in the vault cannot lose its row.
    game_key     TEXT NOT NULL REFERENCES game (key) ON DELETE RESTRICT,
    -- snapshots/<game_key>/<file_name> in the vault.
    file_name    TEXT NOT NULL CHECK (file_name <> ''),
    device       TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    kind         TEXT NOT NULL,
    -- Plain ids, not foreign keys: a session of another device, a parent
    -- that retention dropped.
    session      TEXT,
    parent       TEXT,
    label        TEXT,
    complete     INTEGER NOT NULL CHECK (complete IN (0, 1)),
    file_count   INTEGER NOT NULL CHECK (file_count >= 0),
    bytes        INTEGER NOT NULL CHECK (bytes >= 0),
    failed_count INTEGER NOT NULL CHECK (failed_count >= 0),
    pinned       INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    context_json TEXT NOT NULL DEFAULT '{}',
    -- The last time a check found the saves equal to this snapshot.
    -- Database only: lost on rebuild.
    verified_at  INTEGER,
    -- Since when a sync found the manifest there but could not read it
    -- (locked, damaged). The row is kept meanwhile. Database only.
    unreadable_at INTEGER,
    -- Which write last touched the row, from meta.snapshot_generation. A
    -- sync never removes or changes a row touched after it began reading
    -- the vault.
    recorded_gen INTEGER NOT NULL DEFAULT 0 CHECK (recorded_gen >= 0),
    UNIQUE (game_key, file_name)
) STRICT;

CREATE INDEX snapshot_by_game_time ON snapshot (game_key, created_at);

-- Snapshot rows that were forgotten (retention dropped the manifest), and
-- at which generation. A sync that read the vault before that generation
-- must not add the row back. Pruned once no sync that old can be running.
CREATE TABLE snapshot_tombstone (
    id            TEXT PRIMARY KEY,
    forgotten_gen INTEGER NOT NULL CHECK (forgotten_gen > 0)
) STRICT;

-- One play session. played_s counts only time the game really ran (sleep
-- left out); last_seen_at is the heartbeat.
CREATE TABLE play_session (
    id           TEXT PRIMARY KEY,
    game_key     TEXT NOT NULL REFERENCES game (key) ON DELETE CASCADE,
    copy_id      INTEGER REFERENCES game_copy (id) ON DELETE SET NULL,
    origin       TEXT NOT NULL CHECK (origin IN ('asobia', 'outside')),
    started_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL CHECK (last_seen_at >= started_at),
    ended_at     INTEGER CHECK (ended_at IS NULL OR ended_at >= started_at),
    played_s     INTEGER NOT NULL DEFAULT 0 CHECK (played_s >= 0),
    end_reason   TEXT CHECK ((ended_at IS NULL) = (end_reason IS NULL))
) STRICT;

CREATE INDEX play_session_by_game ON play_session (game_key, started_at);
CREATE UNIQUE INDEX play_session_one_open ON play_session (game_key) WHERE ended_at IS NULL;

-- The store's own playtime count, per account (Steam: localconfig.vdf).
-- Each count belongs to one copy row, so a store app attached to two
-- cards is counted on one of them only.
CREATE TABLE playtime_import (
    provider       TEXT NOT NULL,
    account        TEXT NOT NULL,
    external_id    TEXT NOT NULL CHECK (external_id <> ''),
    copy_id        INTEGER NOT NULL REFERENCES game_copy (id) ON DELETE CASCADE,
    seconds        INTEGER NOT NULL CHECK (seconds >= 0),
    last_played_at INTEGER,
    imported_at    INTEGER NOT NULL,
    PRIMARY KEY (provider, account, external_id),
    FOREIGN KEY (provider, account) REFERENCES account (provider, external_id) ON DELETE CASCADE
) STRICT;

CREATE INDEX playtime_import_by_copy ON playtime_import (copy_id);

-- Restores that were started, so undo knows which ones really ran.
-- target and pre_restore are snapshot ids, plain on purpose (retention
-- may drop those snapshots).
CREATE TABLE restore_op (
    pre_restore TEXT PRIMARY KEY,
    game_key    TEXT NOT NULL REFERENCES game (key) ON DELETE CASCADE,
    target      TEXT NOT NULL,
    state       TEXT NOT NULL CHECK (state IN ('started', 'done', 'failed')),
    at          INTEGER NOT NULL
) STRICT;

CREATE INDEX restore_op_by_game ON restore_op (game_key, at);

CREATE TABLE setting (
    key        TEXT PRIMARY KEY,
    value_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;
