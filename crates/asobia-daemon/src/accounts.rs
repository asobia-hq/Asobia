//! The store accounts that have a game, as `library.list` sends them
//! (`GameSummary::accounts`, protocol 1.1).
//!
//! A game's accounts are the store's play time counts of its copies, one
//! per account (Steam: every account whose `localconfig.vdf` names the
//! app). Each account gets a key of the daemon's own, never the store's id:
//! `<provider>-<10 hex digits>`, the start of a keyed BLAKE3 hash of the
//! provider and the account id under a random key of this installation
//! ([`account_secret`], kept in the database). So a key is the same from
//! listing to listing and run to run, adding an account changes no other
//! key, and nobody can work the Steam id out of it. Its name is cleaned by
//! [`account_name`], and its avatar (`avatarcache` picture the provider
//! found) reaches the window under the cover's rules ([`avatar_of`]).
//!
//! **Gone accounts do not count** (04.12.2026): an account the store's login list
//! (`loginusers.vdf`) no longer names was deleted from this computer, though Steam leaves
//! its `userdata/<id>` folder (`Account::in_login_list == Some(false)`). Its hours are not
//! in the game's total ([`GameAccounts::uncounted`]) and it is not in the ledger. Nothing
//! is deleted: its rows, saves and copies stay, and it counts again the day the list names
//! it again. A list that could not be read marks nobody (the provider says `None`).
//! **Hidden accounts** (`library.hidden_accounts`, the user's own choice) are left out of
//! the total the same way, but they stay in the ledger, so the user sees what is hidden.
//!
//! **Accounts without a name are not shown** (27.11.2026): Steam keeps the data folder of
//! an account the user signed out of (`userdata/<id>`), but drops it from
//! `loginusers.vdf`, so it has no name. Such an account is left out of a game's list,
//! and a game that is not installed and that only such accounts played is not listed at
//! all ([`GameAccounts::only_unnamed`]). Their saves still count: the provider keeps them
//! for `<storeUserId>`. An account whose name only cleans down to nothing is still a
//! named one (the window says "Unnamed account").
//!
//! Account names are personal data. They go to the window, which shows
//! them, and nowhere else: no log line, error or file of the daemon holds
//! one (the database keeps them, see `docs/spec/store.md`). Avatar paths
//! follow the cover's rule: sent to the window, into no log or error.

use std::collections::{HashMap, HashSet};

use asobia_api::{AccountId, EntryKind, HostApi, HostPath, ProviderId};
use asobia_rpc::methods::library::{GameAccount, MAX_GAME_ACCOUNTS};
use asobia_saves::GameKey;
use asobia_store::{Reader, Store, StoreError};
use jiff::Timestamp;
use unicode_normalization::char::is_combining_mark;

/// The longest account name sent (Steam allows 32 characters).
pub const MAX_ACCOUNT_NAME_CHARS: usize = 64;

/// The most combining marks kept on one letter (more stack into a tower
/// that covers the lines around it).
pub const MAX_MARKS_PER_LETTER: usize = 2;

/// The setting that holds this installation's key for account keys.
pub const SECRET_SETTING: &str = "accounts.key_secret";

/// This installation's key for account keys: read from the database, or
/// made (random) and kept there on first use. A new database makes new
/// keys, which only resets the window's account filter.
///
/// Two first calls at once agree: the key is made, if still missing, and
/// read back in one write transaction (the database has one writer), so
/// the second never overwrites the first's key (red team 22.11.2026).
pub fn account_secret(store: &Store) -> Result<[u8; 32], StoreError> {
    if let Some(secret) = store
        .read(|r| r.setting::<String>(SECRET_SETTING))?
        .as_deref()
        .and_then(parse_secret)
    {
        return Ok(secret);
    }
    store.write(move |w| {
        if let Some(secret) = w
            .reader()
            .setting::<String>(SECRET_SETTING)?
            .as_deref()
            .and_then(parse_secret)
        {
            return Ok(secret);
        }
        let secret = random_secret();
        let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
        w.set_setting(SECRET_SETTING, &hex, Timestamp::now())?;
        Ok(secret)
    })
}

fn parse_secret(hex: &str) -> Option<[u8; 32]> {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    bytes.try_into().ok()
}

/// A new random key: 244 random bits from two version 4 UUIDs, spread by BLAKE3.
pub fn random_secret() -> [u8; 32] {
    let mut seed = Vec::with_capacity(32);
    seed.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    seed.extend_from_slice(uuid::Uuid::new_v4().as_bytes());
    *blake3::hash(&seed).as_bytes()
}

/// The key of an account: `<provider>-<10 hex digits>`.
pub fn account_key(secret: &[u8; 32], provider: &str, account_id: &str) -> String {
    let mut input = Vec::with_capacity(provider.len() + account_id.len() + 1);
    input.extend_from_slice(provider.as_bytes());
    input.push(0);
    input.extend_from_slice(account_id.as_bytes());
    let hash = blake3::keyed_hash(secret, &input);
    let hex: String = hash.as_bytes()[..5]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{provider}-{hex}")
}

/// One account of a provider as the listing sees it.
struct Entry {
    key: String,
    /// The cleaned name; `None` when nothing visible is left of it.
    name: Option<String>,
    /// The store gives no name at all (an account the user signed out of).
    unnamed: bool,
    /// The store's login list does not name the account: deleted from this computer.
    gone: bool,
    /// The user hid the account (`library.hidden_accounts`).
    hidden: bool,
    /// The avatar the window may load: only a path the host passes now
    /// as a plain file ([`avatar_of`]); `None` for none.
    avatar: Option<String>,
}

/// Every account of one provider, by account id.
type Book = HashMap<String, Entry>;

/// The accounts of one game, as `library.list` sends them.
pub struct GameAccounts {
    pub accounts: Vec<GameAccount>,
    /// The accounts whose store counts are not added into the game's total playtime: the
    /// gone ones and the hidden ones. A listed account can be in `accounts` too (a
    /// hidden one is).
    pub uncounted: Vec<(ProviderId, AccountId)>,
    /// The game has store counts, and no account with a name played it (only accounts
    /// without one did, or a named one only lists it unplayed): a game that is not
    /// installed is then not listed (see the module docs).
    pub only_unnamed: bool,
}

/// The accounts of each provider, read once per listing. The host looks at
/// each avatar before it is sent (the cover's rules).
pub struct AccountBook<'a> {
    secret: [u8; 32],
    host: &'a dyn HostApi,
    providers: HashMap<String, Book>,
    /// The keys of the accounts the user hid.
    hidden: HashSet<String>,
}

impl<'a> AccountBook<'a> {
    pub fn new(secret: [u8; 32], host: &'a dyn HostApi) -> Self {
        Self {
            secret,
            host,
            providers: HashMap::new(),
            hidden: HashSet::new(),
        }
    }

    /// The account keys the user hid (`library.hidden_accounts`): their hours are not
    /// in a game's total.
    #[must_use]
    pub fn with_hidden(mut self, keys: impl IntoIterator<Item = String>) -> Self {
        self.hidden = keys.into_iter().collect();
        self
    }

    /// The accounts that have `game`: played ones first, then by play
    /// time, then by key; one entry per key (two counts under one key are
    /// merged), at most [`MAX_GAME_ACCOUNTS`]. Accounts without a name and gone ones are
    /// left out; they and the hidden ones are named in `uncounted` (see the module docs).
    pub fn of_game(&mut self, r: &Reader<'_>, game: &GameKey) -> Result<GameAccounts, StoreError> {
        let mut out: Vec<GameAccount> = Vec::new();
        let mut counted = false;
        let mut uncounted = Vec::new();
        for count in r.imported_playtimes_of_game(game)? {
            // The account row exists (a foreign key); a missing one is skipped.
            let Some(entry) = self.book(r, &count.provider)?.get(&count.account.0) else {
                continue;
            };
            counted = true;
            if entry.gone || entry.hidden {
                uncounted.push((count.provider.clone(), count.account.clone()));
            }
            if entry.unnamed || entry.gone {
                continue;
            }
            let (key, name) = (&entry.key, &entry.name);
            let avatar = &entry.avatar;
            let played = count.seconds > 0 || count.last_played_at.is_some();
            match out.iter_mut().find(|a| &a.key == key) {
                Some(same) => {
                    same.played |= played;
                    same.playtime_s = same.playtime_s.max(count.seconds);
                    same.last_played = same.last_played.max(count.last_played_at);
                    if same.name.is_none() {
                        same.name.clone_from(name);
                    }
                    if same.avatar.is_none() {
                        same.avatar.clone_from(avatar);
                    }
                }
                None => out.push(GameAccount {
                    key: key.clone(),
                    name: name.clone(),
                    played,
                    playtime_s: count.seconds,
                    last_played: count.last_played_at,
                    avatar: avatar.clone(),
                }),
            }
        }
        out.sort_by(|a, b| {
            (b.played, b.playtime_s)
                .cmp(&(a.played, a.playtime_s))
                .then_with(|| a.key.cmp(&b.key))
        });
        out.truncate(MAX_GAME_ACCOUNTS);
        Ok(GameAccounts {
            uncounted,
            only_unnamed: counted && !out.iter().any(|a| a.played),
            accounts: out,
        })
    }

    fn book(&mut self, r: &Reader<'_>, provider: &ProviderId) -> Result<&Book, StoreError> {
        if !self.providers.contains_key(&provider.0) {
            let host = self.host;
            let book = r
                .accounts(provider)?
                .into_iter()
                .map(|stored| {
                    let key = account_key(&self.secret, &provider.0, &stored.account.id.0);
                    let raw = stored.account.display_name.as_deref();
                    let entry = Entry {
                        hidden: self.hidden.contains(&key),
                        key,
                        name: raw.and_then(account_name),
                        unnamed: raw.is_none_or(|n| n.trim().is_empty()),
                        gone: stored.account.in_login_list == Some(false),
                        avatar: stored
                            .account
                            .avatar
                            .as_ref()
                            .and_then(|p| avatar_of(p, host)),
                    };
                    (stored.account.id.0, entry)
                })
                .collect();
            self.providers.insert(provider.0.clone(), book);
        }
        Ok(self.providers.entry(provider.0.clone()).or_default())
    }
}

/// The avatar the window shows, as a path: only a path the host passes now
/// as a plain file (local, no link or junction on the way, a disk file),
/// the cover's rule ([`crate::library::cover_of`]). The window opens it
/// as a `file:` URL, and a link there could lead it to a network share.
fn avatar_of(path: &HostPath, host: &dyn HostApi) -> Option<String> {
    if !path.is_local_absolute(host.os()) {
        return None;
    }
    host.stat(path)
        .is_ok_and(|s| s.kind == EntryKind::File)
        .then(|| path.as_str().to_owned())
}

/// An account name as the window may show it:
///
/// - control characters and the invisible formatting characters that
///   reorder or hide text (bidi controls, zero-width marks) dropped;
/// - letters that draw nothing (Hangul fillers, the blank Braille pattern,
///   variation selectors) dropped, so no name is a blank that looks like
///   text;
/// - at most [`MAX_MARKS_PER_LETTER`] combining marks on one letter, and
///   none without a letter;
/// - runs of spaces made one, trimmed, at most [`MAX_ACCOUNT_NAME_CHARS`].
///
/// `None` when nothing visible is left (the window shows "Unnamed
/// account"). Plain text: markup stays as it is, and the window never reads
/// it as markup.
pub fn account_name(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut count = 0;
    let mut space = false;
    let mut marks = 0;
    for c in raw.chars() {
        if c.is_control() || c.is_whitespace() {
            space = !out.is_empty();
            continue;
        }
        if is_invisible(c) {
            continue;
        }
        if is_combining_mark(c) {
            if out.is_empty() || space || marks == MAX_MARKS_PER_LETTER {
                continue;
            }
            if count == MAX_ACCOUNT_NAME_CHARS {
                break;
            }
            marks += 1;
            out.push(c);
            count += 1;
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
        marks = 0;
        out.push(c);
        count += 1;
    }
    (!out.is_empty()).then_some(out)
}

/// Characters that hide or reorder the text around them, or draw nothing:
/// the format characters (Unicode category Cf) of that kind, Hangul fillers,
/// the blank Braille pattern, the combining grapheme joiner, and variation
/// selectors.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{AD}'
            | '\u{34F}'
            | '\u{61C}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E007F}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_api::HostOs;
    use asobia_api::fake_host::FakeHost;

    /// The avatar follows the cover's rules: a plain local file or nothing.
    #[test]
    fn an_avatar_is_a_plain_local_file_or_none() {
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(
            r"C:\Steam\config\avatarcache\76561198083722517.png",
            b"a picture",
        );
        host.add_dir(r"C:\Steam\config\avatarcache\folder");
        for (path, want) in [
            (
                r"C:\Steam\config\avatarcache\76561198083722517.png",
                Some(r"C:\Steam\config\avatarcache\76561198083722517.png"),
            ),
            (r"C:\Steam\config\avatarcache\gone.png", None),
            (r"C:\Steam\config\avatarcache\folder", None),
            (r"\\192.0.2.1\share\face.png", None),
            (r"avatarcache\face.png", None),
        ] {
            assert_eq!(
                avatar_of(&HostPath::new(path), &host).as_deref(),
                want,
                "{path}"
            );
        }
    }

    /// Red team (22.11.2026): two first calls at once each made a key and
    /// the second overwrote the first, so keys changed under a listing.
    #[test]
    fn first_calls_at_once_agree_on_one_key() {
        for _ in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::open(&dir.path().join("asobia.sqlite")).unwrap();
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    let store = store.clone();
                    std::thread::spawn(move || account_secret(&store).unwrap())
                })
                .collect();
            let keys: Vec<[u8; 32]> = threads.into_iter().map(|t| t.join().unwrap()).collect();
            assert!(keys.windows(2).all(|w| w[0] == w[1]));
            assert_eq!(account_secret(&store).unwrap(), keys[0], "and it stays");
        }
    }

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

    /// Red team L4: blank-looking letters and towers of combining marks.
    #[test]
    fn blank_letters_and_mark_towers_are_cut() {
        for blank in [
            "\u{3164}",
            "\u{115F}\u{1160}",
            "\u{FFA0}\u{FFA0}",
            "\u{2800}\u{2800}\u{2800}",
            "\u{3164} \u{2800}",
            "\u{FE0F}\u{034F}",
            "\u{0301}\u{0301}",
        ] {
            assert_eq!(
                account_name(blank),
                None,
                "{:?}",
                blank.escape_unicode().to_string()
            );
        }
        assert_eq!(
            account_name("\u{3164}Mori\u{2800}").as_deref(),
            Some("Mori")
        );
        let zalgo = format!("a{}b", "\u{0300}\u{0301}\u{0302}\u{0303}".repeat(10));
        assert_eq!(account_name(&zalgo).as_deref(), Some("a\u{0300}\u{0301}b"));
        // Composed letters with their usual marks stay.
        assert_eq!(account_name("Zoe\u{0308}").as_deref(), Some("Zoe\u{0308}"));
        assert_eq!(account_name("Ёлка").as_deref(), Some("Ёлка"));
    }

    /// Red team L5: keys were the store's order (`steam-1`, ...): a new
    /// account renumbered the others, and the order told the ids apart.
    #[test]
    fn keys_are_stable_keyed_and_tell_nothing() {
        let secret = [7u8; 32];
        let key = account_key(&secret, "steam", "1001");
        assert_eq!(key, account_key(&secret, "steam", "1001"), "stable");
        assert_eq!(key.len(), "steam-".len() + 10);
        assert!(key.starts_with("steam-"));
        assert!(key["steam-".len()..].bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!key.contains("1001"));
        assert_ne!(key, account_key(&secret, "steam", "1002"));
        assert_ne!(key, account_key(&[8u8; 32], "steam", "1001"), "keyed");
        // No provider/id confusion: "a" + "b\0c" is not "a\0b" + "c".
        assert_ne!(
            account_key(&secret, "steam", "1"),
            account_key(&secret, "stea", "m1")
        );
    }
}
