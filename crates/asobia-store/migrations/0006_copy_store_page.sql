-- Schema version 6 of the Asobia index. See docs/spec/store.md.
--
-- One change: `game_copy` grows `store_page_json`, where the store's public
-- page of the copy's game is found (Epic: the catalog namespace, item id and
-- app name of its install manifest), as the provider said it in its last
-- scan: a JSON object {namespace, item_id, app_name}. The daemon looks the
-- page up for the game page's About tab (docs/spec/providers.md, "Store
-- page"). NULL for a copy with none. A migration that shipped is never edited.

ALTER TABLE game_copy ADD COLUMN store_page_json TEXT;
