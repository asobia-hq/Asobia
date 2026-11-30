-- Schema version 2 of the Asobia index. See docs/spec/store.md.
--
-- One change: `game` grows the flag `no_save`, the user's word that a game
-- keeps no saves (game.set_no_saves, protocol 1.6). It lives with the game's
-- row, next to `hidden`, because it must also hold for games the games file
-- never names (Steam's). Flags are 0 or 1, checked; a migration that shipped
-- is never edited.

ALTER TABLE game ADD COLUMN no_save INTEGER NOT NULL DEFAULT 0 CHECK (no_save IN (0, 1));
