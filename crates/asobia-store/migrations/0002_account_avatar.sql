-- Schema version 2 of the Asobia index. See docs/spec/store.md.
--
-- The account's avatar picture: the absolute local path the Steam provider
-- found in `config/avatarcache/`, or NULL when there is none. A path is
-- personal data like the account's name: it goes to the window, never into
-- a log or an error.

ALTER TABLE account ADD COLUMN avatar TEXT;
