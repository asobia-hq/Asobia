-- Schema version 4 of the Asobia index. See docs/spec/store.md.
--
-- One change: `account` grows `in_login_list`, whether the store's own list of
-- accounts that signed in on this computer (Steam: loginusers.vdf) names the
-- account. 1: it does. 0: it does not, the account is gone (deleted from the
-- computer, its data folder left over), and what it played is not counted.
-- NULL: not known (the list could not be read, or a row from before this
-- version, until the next scan). A migration that shipped is never edited.

ALTER TABLE account ADD COLUMN in_login_list INTEGER CHECK (in_login_list IN (0, 1));
