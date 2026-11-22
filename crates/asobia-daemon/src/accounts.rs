//! The store accounts that have a game, as `library.list` sends them
//! (`GameSummary::accounts`, protocol 1.1).
//!
//! A game's accounts are the store's play time counts of its copies, one
//! per account (Steam: every account whose `localconfig.vdf` names the
//! app). Each account gets a key of the daemon's own (`steam-1`,
//! `steam-2`, ... in the store's account order), never the store's id, and
//! its name cleaned by [`account_name`].
//!
//! Account names are personal data. They go to the window, which shows
//! them, and nowhere else: no log line, error or file of the daemon holds
//! one (the database keeps them, see `docs/spec/store.md`).

use std::collections::HashMap;

use asobia_api::ProviderId;
use asobia_rpc::methods::library::{GameAccount, MAX_GAME_ACCOUNTS};
use asobia_saves::GameKey;
use asobia_store::{Reader, StoreError};

/// The longest account name sent (Steam allows 32 characters).
pub const MAX_ACCOUNT_NAME_CHARS: usize = 64;

/// (key, cleaned name) of every account of one provider, by account id.
type Book = HashMap<String, (String, Option<String>)>;

/// The accounts of each provider, read once per listing.
#[derive(Default)]
pub struct AccountBook {
    providers: HashMap<String, Book>,
}

impl AccountBook {
    /// The accounts that have `game`: played ones first, then by play
    /// time, then by key; at most [`MAX_GAME_ACCOUNTS`].
    pub fn of_game(
        &mut self,
        r: &Reader<'_>,
        game: &GameKey,
    ) -> Result<Vec<GameAccount>, StoreError> {
        let mut out = Vec::new();
        for count in r.imported_playtimes_of_game(game)? {
            // The account row exists (a foreign key); a missing one is skipped.
            let Some((key, name)) = self.book(r, &count.provider)?.get(&count.account.0) else {
                continue;
            };
            out.push(GameAccount {
                key: key.clone(),
                name: name.clone(),
                played: count.seconds > 0 || count.last_played_at.is_some(),
                playtime_s: count.seconds,
                last_played: count.last_played_at,
            });
        }
        out.sort_by(|a, b| {
            (b.played, b.playtime_s)
                .cmp(&(a.played, a.playtime_s))
                .then_with(|| a.key.cmp(&b.key))
        });
        out.truncate(MAX_GAME_ACCOUNTS);
        Ok(out)
    }

    fn book(&mut self, r: &Reader<'_>, provider: &ProviderId) -> Result<&Book, StoreError> {
        if !self.providers.contains_key(&provider.0) {
            let book = r
                .accounts(provider)?
                .into_iter()
                .enumerate()
                .map(|(i, stored)| {
                    let key = format!("{}-{}", provider.0, i + 1);
                    let name = stored
                        .account
                        .display_name
                        .as_deref()
                        .and_then(account_name);
                    (stored.account.id.0, (key, name))
                })
                .collect();
            self.providers.insert(provider.0.clone(), book);
        }
        Ok(self.providers.entry(provider.0.clone()).or_default())
    }
}

/// An account name as the window may show it: control characters and the
/// invisible formatting characters that reorder or hide text (bidi
/// controls, zero-width marks) dropped, runs of spaces made one, trimmed,
/// at most [`MAX_ACCOUNT_NAME_CHARS`]. `None` when nothing is left. Plain
/// text: markup stays as it is, and the window never reads it as markup.
pub fn account_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    for c in raw.chars() {
        if c.is_control() || c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if is_invisible_format(c) {
            continue;
        }
        if space {
            if count + 1 >= MAX_ACCOUNT_NAME_CHARS {
                break;
            }
            out.push(' ');
            count += 1;
            space = false;
        }
        if count == MAX_ACCOUNT_NAME_CHARS {
            break;
        }
        out.push(c);
        count += 1;
    }
    (!out.is_empty()).then_some(out)
}

/// Format characters (Unicode category Cf) that change how the text
/// around them reads, or hide: the soft hyphen, the Arabic letter mark,
/// the Mongolian vowel separator, zero-width and bidi controls, word
/// joiners and invisible operators, the byte order mark, interlinear
/// annotation marks and tag characters.
fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{61C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_names_are_plain_short_and_visible() {
        assert_eq!(
            account_name("  Player  One ").as_deref(),
            Some("Player One")
        );
        assert_eq!(
            account_name("a\u{202E}gnp\u{200B}\nb\tc").as_deref(),
            Some("agnp b c")
        );
        assert_eq!(account_name("\u{200B}\u{202E} \n"), None);
        assert_eq!(account_name(""), None);
        let long = account_name(&"Я".repeat(500)).unwrap();
        assert_eq!(long.chars().count(), MAX_ACCOUNT_NAME_CHARS);
        let spaced = account_name(&"ab ".repeat(100)).unwrap();
        assert!(spaced.chars().count() <= MAX_ACCOUNT_NAME_CHARS);
        assert!(!spaced.ends_with(' '));
        assert_eq!(
            account_name("<b>x</b>").as_deref(),
            Some("<b>x</b>"),
            "plain text: the window shows it as such"
        );
    }
}
