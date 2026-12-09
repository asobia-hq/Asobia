-- Schema version 5 of the Asobia index. See docs/spec/store.md.
--
-- One change: `game_copy` grows `remote_assets_json`, the pictures a store
-- publishes at an address for the copy (Epic: the launcher's catalog cache
-- lists them), as the provider said them in its last scan: a JSON array of
-- {kind, url, language, width, height}. The daemon downloads them under the
-- provider's `media_hosts` (docs/spec/providers.md, "Remote assets"), so the
-- window has covers from the last run before the first scan ends. '[]' for a
-- copy with none. A migration that shipped is never edited.

ALTER TABLE game_copy ADD COLUMN remote_assets_json TEXT NOT NULL DEFAULT '[]';
