-- Data in the shape of schema version 6, as a released v6 database could
-- hold it. The migration test builds the schema with migrations 1..6,
-- loads this, and opens it with the current code. Never edit after a
-- release that wrote version 6; add v7.sql with the next migration.

INSERT OR REPLACE INTO meta (key, value) VALUES
    ('created_by', 'asobia 0.1.0'),
    ('vault_id', '0193a5e2-7c1d-7000-8000-000000000001'),
    ('snapshot_generation', '2'),
    ('instance_id', '0193a5e2-7c1d-7000-8000-0000000000aa');

INSERT INTO snapshot_tombstone (id, forgotten_gen) VALUES
    ('0193a5e2-7c1d-7000-8000-000000000101', 2);

INSERT INTO game (key, title, sort_title, title_by_user, favorite, hidden, no_save, added_at) VALUES
    ('steam-1245620', 'ELDEN RING', 'elden ring', 0, 1, 0, 0, 1763316000000000000),
    ('local-0193a5e2-7c1d-7000-8000-00000000000a', 'My Game', 'my game', 1, 0, 0, 1, 1763316100000000000);

INSERT INTO game_ext_id (game_key, namespace, value) VALUES
    ('steam-1245620', 'steam', '1245620');

-- Version 2's and 4's own shape: an account with its avatar picture on disk, and whether
-- the login list names it.
INSERT INTO account (provider, external_id, display_name, most_recent, has_local_data,
                      avatar, store_user_ids_json, first_seen_at, last_seen_at, in_login_list) VALUES
    ('steam', '123456789', 'Somebody', 1, 1,
     '<steam>/config/avatarcache/76561198083722517.png',
     '[{"value":"123456789","form":"store_folder"},{"value":"76561198083722517","form":"store_global"}]',
     1763316000000000000, 1763316000000000000, 1);

INSERT INTO game_copy (id, game_key, provider, account, external_id, title, kind, install_state,
                       library_dir, install_dir, size_bytes, build, save_root, save_base,
                       store_game_id, local_assets_json, store_cloud, anti_cheat,
                       parent_external_id, first_seen_at, last_seen_at, removed_at,
                       remote_assets_json, store_page_json) VALUES
    (1, 'steam-1245620', 'steam', NULL, '1245620', 'ELDEN RING', 'game', 'installed',
     '<library>', '<library>/steamapps/common/ELDEN RING', 50000000000, '15634921',
     '<steam>', '<library>/steamapps/common/ELDEN RING', '1245620',
     '[{"kind":"cover","language":null,"high_res":false,"path":"<steam>/appcache/librarycache/1245620/library_600x900.jpg"}]',
     1, NULL, NULL, 1763316000000000000, 1763316000000000000, NULL,
     '[{"kind":"cover","url":"https://cdn.example/cover.jpg"}]',
     '{"namespace":"ns0001","item_id":"item0001","app_name":"MadeUpApp"}');

INSERT INTO save_config (game_key, ludusavi_entry, ludusavi_confirmed, updated_at) VALUES
    ('steam-1245620', 'ELDEN RING', 0, 1763316000000000000),
    ('local-0193a5e2-7c1d-7000-8000-00000000000a', NULL, 0, 1763316100000000000);

INSERT INTO save_rule (game_key, kind, position, text) VALUES
    ('local-0193a5e2-7c1d-7000-8000-00000000000a', 'rule', 0, '<winAppData>/MyGame'),
    ('local-0193a5e2-7c1d-7000-8000-00000000000a', 'exclusion', 0, '**/*.log');

INSERT INTO snapshot (id, game_key, file_name, device, created_at, kind, session, parent,
                      label, complete, file_count, bytes, failed_count, pinned,
                      context_json, verified_at, unreadable_at, recorded_gen) VALUES
    ('0193a5e2-7c1d-7000-8000-000000000100', 'steam-1245620',
     '20261116T180255Z-0193a5e2-7c1d-7000-8000-00000000d1a9-0193a5e2-7c1d-7000-8000-000000000100.json',
     '0193a5e2-7c1d-7000-8000-00000000d1a9', 1763316175000000000, 'pre_launch',
     '0193a5e2-7c1d-7000-8000-000000000200', NULL, NULL, 1, 2, 28967900, 0, 1,
     '{"provider":"steam"}', 1763316175000000000, NULL, 1);

INSERT INTO play_session (id, game_key, copy_id, origin, started_at, last_seen_at, ended_at,
                          played_s, end_reason) VALUES
    ('0193a5e2-7c1d-7000-8000-000000000200', 'steam-1245620', 1, 'asobia',
     1763316180000000000, 1763319780000000000, 1763319780000000000, 3600, 'exited');

INSERT INTO playtime_import (provider, account, external_id, copy_id, seconds, last_played_at, imported_at) VALUES
    ('steam', '123456789', '1245620', 1, 7200, 1763000000000000000, 1763316000000000000);

INSERT INTO restore_op (pre_restore, game_key, target, state, at) VALUES
    ('0193a5e2-7c1d-7000-8000-000000000300', 'steam-1245620',
     '0193a5e2-7c1d-7000-8000-000000000100', 'done', 1763320000000000000);

INSERT INTO setting (key, value_json, updated_at) VALUES
    ('saves.strict', 'false', 1763316000000000000);
