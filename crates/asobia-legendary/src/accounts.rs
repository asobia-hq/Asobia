//! The Epic accounts Asobia signed in through legendary: one legendary configuration
//! folder per account (`<data>/epic/<key>/`, given to legendary as
//! `LEGENDARY_CONFIG_PATH`), so every account is signed in at once and switching is
//! instant. legendary keeps one sign-in per folder and has no command to switch.
//!
//! ```text
//! <data>/epic/
//!   accounts.json        the list: key, name (personal: to the window only), games, apps, added
//!   prerequisites.json   Windows components games listed, kept for later
//!   <key>/               legendary's own folder for this account
//!     config.ini         written by Asobia: no update checks, no update notice
//!     user.json          legendary's tokens: never read by Asobia, only looked for and
//!                        deleted on sign-out, moved whole to a row that is there already
//!     installed.json     the games legendary installed for this account (read: names)
//!     asobia-new-account Asobia's mark: a new sign-in made this folder (see below)
//! ```
//!
//! **No list is not always "no games".** A folder a new sign-in made holds the mark and no
//! `installed.json` until legendary installs a game: no games. A listed account whose
//! folder is gone, or whose folder has neither the mark nor a list (it went and a later
//! run made it again, empty), cannot tell: its games may be on the disk all the same.
//!
//! The key is Asobia's own ([`AccountKey`]), never Epic's id. The folder is in the
//! daemon's data folder, which belongs to the user only; it is outside the copies of
//! saves, the logs and any report.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::ids::{AccountKey, AppName};
use crate::output::{MAX_LISTED_APPS, install_path, installed_apps};

/// The file of legendary's tokens. Asobia never opens it: it only asks whether it is
/// there (signed in), deletes it on sign-out and moves it whole to another account's folder.
pub const CREDENTIALS_FILE: &str = "user.json";

/// legendary's list of installed games in an account's folder.
pub const INSTALLED_FILE: &str = "installed.json";

/// Asobia's mark in the folder a new sign-in made (legendary never writes or deletes it):
/// without a list of installed games, only such a folder has "no games". The folder
/// legendary's runs make again after it went has no mark (`Accounts::prepare`).
pub const NEW_FOLDER_MARK: &str = "asobia-new-account";

/// The list of accounts.
pub const ACCOUNTS_FILE: &str = "accounts.json";

/// The most accounts kept.
pub const MAX_ACCOUNTS: usize = 8;

/// The largest `installed.json` read.
pub const MAX_INSTALLED_BYTES: u64 = 16 * 1024 * 1024;

/// What Asobia writes into an account's `config.ini`: legendary asks its own server for
/// news of its versions otherwise, and prints a notice about them.
pub const CONFIG_INI: &str =
    "[Legendary]\ndisable_update_check = true\ndisable_update_notice = true\n";

/// One account.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub key: AccountKey,
    /// The account's display name, as legendary's status said it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// How many games the account owns, as the last listing said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub games: Option<u32>,
    /// Validated app names from the same listing, shared by cheap account snapshots.
    /// Older files only have the count. Never used to authorize an install or a launch.
    #[serde(default, serialize_with = "write_apps", deserialize_with = "read_apps")]
    pub apps: Arc<[AppName]>,
    /// When it was added (Unix seconds); the order of the accounts.
    #[serde(default)]
    pub added: u64,
}

fn write_apps<S: serde::Serializer>(apps: &[AppName], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(apps.iter().map(AppName::as_str))
}

fn read_apps<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Arc<[AppName]>, D::Error> {
    Ok(Vec::<String>::deserialize(d)?
        .into_iter()
        .filter_map(|s| AppName::new(&s))
        .take(MAX_LISTED_APPS)
        .collect())
}

// Not derived: the name is personal.
impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Account")
            .field("key", &self.key)
            .field("name", &self.name.is_some())
            .field("games", &self.games)
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    accounts: Vec<Account>,
}

impl<'de> Deserialize<'de> for AccountKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        AccountKey::new(&text).ok_or_else(|| serde::de::Error::custom("not an account key"))
    }
}

impl Serialize for AccountKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// The accounts; see the module docs.
pub struct Accounts {
    root: PathBuf,
    list: Mutex<Vec<Account>>,
}

impl Accounts {
    /// The accounts kept in `root` (`<data>/epic`). A list that cannot be read is put
    /// aside (`accounts.json.bad`) and the list starts empty; the folders stay.
    pub fn open(root: &Path) -> Self {
        let path = root.join(ACCOUNTS_FILE);
        let list = match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<File>(&bytes) {
                Ok(file) if file.version == 1 => {
                    let mut list = file.accounts;
                    list.truncate(MAX_ACCOUNTS);
                    list
                }
                _ => {
                    let _ = std::fs::rename(&path, root.join("accounts.json.bad"));
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        Self {
            root: root.to_path_buf(),
            list: Mutex::new(list),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Every account, oldest first.
    pub fn list(&self) -> Vec<Account> {
        self.lock().clone()
    }

    pub fn get(&self, key: &AccountKey) -> Option<Account> {
        self.lock().iter().find(|a| &a.key == key).cloned()
    }

    /// The account's legendary folder.
    pub fn folder(&self, key: &AccountKey) -> PathBuf {
        self.root.join(key.as_str())
    }

    /// Whether legendary holds a sign-in for the account (its token file is there; it is
    /// never opened).
    pub fn signed_in(&self, key: &AccountKey) -> bool {
        self.folder(key).join(CREDENTIALS_FILE).is_file()
    }

    /// The accounts with a sign-in, oldest first.
    pub fn signed_in_keys(&self) -> Vec<AccountKey> {
        self.list()
            .into_iter()
            .map(|a| a.key)
            .filter(|k| self.signed_in(k))
            .collect()
    }

    /// The games legendary installed for the account: none when its folder was made by a
    /// new sign-in and has no list yet; `None` when it cannot tell: its list is there but
    /// cannot be read (too large, cut short by a crash of legendary, which writes it in
    /// place), or its folder is gone or was made again (no list and no mark). That is not
    /// "no games".
    pub fn installed(&self, key: &AccountKey) -> Option<Vec<AppName>> {
        match self.installed_text(key) {
            Ok(None) => Some(Vec::new()),
            Ok(Some(text)) => installed_apps(&text),
            Err(()) => None,
        }
    }

    /// The folder legendary installed `app` to for the account (its `install_path`), as
    /// legendary wrote it: the caller checks it before any use.
    pub fn install_path(&self, key: &AccountKey, app: &AppName) -> Option<String> {
        self.installed_text(key)
            .ok()
            .flatten()
            .and_then(|text| install_path(&text, app))
    }

    /// Whether every list of installed games Asobia may hold can be read: each listed
    /// account's (none cut short or too large), and no account folder outside the list
    /// holds one (a list of accounts that could not be read is put aside, while its
    /// folders stay). Only then does "no account lists it" mean the game is not there.
    /// With no account and no such folder, no account can hold the game: the game is gone
    /// (the player signed out of the last account after its games went). A listed account
    /// without its folder cannot tell ([`Accounts::installed`]).
    pub fn all_lists_readable(&self) -> bool {
        let list = self.list();
        list.iter().all(|a| self.installed(&a.key).is_some()) && !self.lists_outside(&list)
    }

    /// Whether an account folder that is not in `list` holds a list of installed games, or
    /// the folder of the accounts cannot be read (cannot tell). None there at all: no,
    /// unless accounts are listed (their folders went with it: cannot tell).
    fn lists_outside(&self, list: &[Account]) -> bool {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(e) => return e.kind() != std::io::ErrorKind::NotFound || !list.is_empty(),
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return true;
            };
            let name = entry.file_name();
            let Some(key) = name.to_str().and_then(AccountKey::new) else {
                continue;
            };
            let listed = list.iter().any(|a| a.key == key);
            if !listed && std::fs::symlink_metadata(self.folder(&key).join(INSTALLED_FILE)).is_ok()
            {
                return true;
            }
        }
        false
    }

    /// The text of the account's `installed.json`: `Ok(None)` when there is none yet in a
    /// folder a new sign-in made ([`NEW_FOLDER_MARK`]), `Err` when it cannot be read (too
    /// large, not a file) or the folder cannot tell (gone, or made again without the mark).
    fn installed_text(&self, key: &AccountKey) -> Result<Option<String>, ()> {
        let folder = self.folder(key);
        let path = folder.join(INSTALLED_FILE);
        let meta = match std::fs::metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return if folder.join(NEW_FOLDER_MARK).is_file() {
                    Ok(None)
                } else {
                    Err(())
                };
            }
            Err(_) => return Err(()),
        };
        if !meta.is_file() || meta.len() > MAX_INSTALLED_BYTES {
            return Err(());
        }
        std::fs::read_to_string(&path).map(Some).map_err(|_| ())
    }

    /// The account that installed `app`: the first whose legendary folder lists it.
    pub fn owner_of(&self, app: &AppName) -> Option<AccountKey> {
        self.list()
            .into_iter()
            .map(|a| a.key)
            .find(|k| self.installed(k).is_some_and(|games| games.contains(app)))
    }

    /// Makes the account's folder and its `config.ini` (written again every time). A
    /// folder made here again after it went has no [`NEW_FOLDER_MARK`]: it cannot say "no
    /// games" until legendary writes a list into it.
    pub fn prepare(&self, key: &AccountKey) -> std::io::Result<()> {
        let folder = self.folder(key);
        std::fs::create_dir_all(&folder)?;
        write_whole(&folder.join("config.ini"), CONFIG_INI.as_bytes())
    }

    /// [`Accounts::prepare`] for a new sign-in, which makes the folder: also its
    /// [`NEW_FOLDER_MARK`], so its missing list is "no games".
    pub fn prepare_new(&self, key: &AccountKey) -> std::io::Result<()> {
        self.prepare(key)?;
        write_whole(
            &self.folder(key).join(NEW_FOLDER_MARK),
            b"Asobia made this folder for a new sign-in.
",
        )
    }

    /// Adds the account, or replaces the one of the same key, and keeps the list.
    pub fn put(&self, account: Account) -> std::io::Result<()> {
        let mut list = self.lock();
        match list.iter_mut().find(|a| a.key == account.key) {
            Some(old) => *old = account,
            None => {
                if list.len() >= MAX_ACCOUNTS {
                    return Err(std::io::Error::other("too many accounts"));
                }
                list.push(account);
            }
        }
        self.save(&list)
    }

    /// Whether another account may still be added.
    pub fn has_room(&self) -> bool {
        self.lock().len() < MAX_ACCOUNTS
    }

    /// Deletes legendary's sign-in of the account (its token file), if any.
    pub fn forget_credentials(&self, key: &AccountKey) -> std::io::Result<()> {
        match std::fs::remove_file(self.folder(key).join(CREDENTIALS_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Moves a sign-in (the token file, never opened) from one account's folder to
    /// another's: a new sign-in of an account that is in the list already, signed out.
    pub fn move_credentials(&self, from: &AccountKey, to: &AccountKey) -> std::io::Result<()> {
        let (source, target) = (self.folder(from), self.folder(to));
        std::fs::rename(source.join(CREDENTIALS_FILE), target.join(CREDENTIALS_FILE))
    }

    /// Deletes the account's folder (tokens, legendary's caches, its list of installed
    /// games: never a game's own files, which are elsewhere), then drops it from the list.
    /// A folder that cannot go keeps the account in the list.
    pub fn remove(&self, key: &AccountKey) -> std::io::Result<()> {
        self.remove_folder(key)?;
        let mut list = self.lock();
        list.retain(|a| &a.key != key);
        self.save(&list)
    }

    /// Deletes the account's folder only (a sign-in that did not finish).
    pub fn remove_folder(&self, key: &AccountKey) -> std::io::Result<()> {
        let folder = self.folder(key);
        // Never a link: only a plain folder of ours goes.
        match std::fs::symlink_metadata(&folder) {
            Ok(m) if m.is_dir() => std::fs::remove_dir_all(&folder),
            Ok(_) => Err(std::io::Error::other("not a plain folder")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn save(&self, list: &[Account]) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.root)?;
        let file = File {
            version: 1,
            accounts: list.to_vec(),
        };
        let bytes = serde_json::to_vec_pretty(&file).map_err(std::io::Error::other)?;
        write_whole(&self.root.join(ACCOUNTS_FILE), &bytes)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Account>> {
        self.list.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Writes a file whole: a draft, synced, renamed over.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".draft");
    let draft = PathBuf::from(draft);
    {
        let mut file = std::fs::File::create(&draft)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&draft, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: u8) -> AccountKey {
        AccountKey::new(&format!("{n:016x}")).unwrap_or_else(AccountKey::random)
    }

    #[test]
    fn accounts_are_kept_across_opens_and_bad_files_are_put_aside() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let accounts = Accounts::open(dir.path());
        assert!(accounts.list().is_empty());
        let a = Account {
            key: key(1),
            name: Some("Player One".into()),
            games: Some(3),
            apps: AppName::new("OneGame").into_iter().collect(),
            added: 10,
        };
        accounts.put(a.clone()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(Accounts::open(dir.path()).list(), vec![a.clone()]);
        std::fs::write(dir.path().join(ACCOUNTS_FILE), b"{broken")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(Accounts::open(dir.path()).list().is_empty());
        assert!(dir.path().join("accounts.json.bad").is_file());
        assert!(!format!("{a:?}").contains("Player"));
        assert!(!format!("{a:?}").contains("OneGame"));
    }

    #[test]
    fn older_accounts_with_only_a_count_still_load() {
        let json = r#"{"key":"0123456789abcdef","games":41}"#;
        let old: Account = serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(old.games, Some(41));
        assert!(old.apps.is_empty());
        let json = r#"{"key":"0123456789abcdef","apps":["Good","../Bad","-x","Game.two"]}"#;
        let new: Account = serde_json::from_str(json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            new.apps.iter().map(AppName::as_str).collect::<Vec<_>>(),
            ["Good", "Game.two"]
        );
    }

    #[test]
    fn a_folder_has_its_config_and_the_sign_in_is_its_token_file() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let accounts = Accounts::open(dir.path());
        let k = key(2);
        accounts.prepare(&k).unwrap_or_else(|e| panic!("{e}"));
        let ini =
            std::fs::read_to_string(accounts.folder(&k).join("config.ini")).unwrap_or_default();
        assert!(ini.contains("disable_update_check = true"));
        assert!(!accounts.signed_in(&k));
        std::fs::write(accounts.folder(&k).join(CREDENTIALS_FILE), b"{}")
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(accounts.signed_in(&k));
        accounts
            .forget_credentials(&k)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!accounts.signed_in(&k));
        accounts
            .forget_credentials(&k)
            .unwrap_or_else(|e| panic!("{e}"));
    }

    #[test]
    fn the_owner_of_a_game_is_the_account_whose_folder_lists_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let accounts = Accounts::open(dir.path());
        for n in [1, 2] {
            accounts
                .prepare_new(&key(n))
                .unwrap_or_else(|e| panic!("{e}"));
            accounts
                .put(Account {
                    key: key(n),
                    name: None,
                    games: None,
                    apps: Arc::default(),
                    added: u64::from(n),
                })
                .unwrap_or_else(|e| panic!("{e}"));
        }
        std::fs::write(
            accounts.folder(&key(2)).join(INSTALLED_FILE),
            br#"{"Sugar": {}}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let sugar = AppName::new("Sugar").unwrap_or_else(|| panic!("plain"));
        assert_eq!(accounts.owner_of(&sugar), Some(key(2)));
        assert_eq!(accounts.installed(&key(1)), Some(Vec::<AppName>::new()));
        // A list cut short (legendary writes it in place) is not "no games".
        std::fs::write(accounts.folder(&key(1)).join(INSTALLED_FILE), br#"{"Kingl"#)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(accounts.installed(&key(1)), None);
        accounts.remove(&key(2)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(accounts.owner_of(&sugar), None);
        assert!(!accounts.folder(&key(2)).exists());
        assert_eq!(accounts.list().len(), 1);
    }

    #[test]
    fn there_is_room_for_eight_accounts() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let accounts = Accounts::open(dir.path());
        for n in 0..MAX_ACCOUNTS {
            let n = u8::try_from(n).unwrap_or(0);
            accounts
                .put(Account {
                    key: key(n),
                    name: None,
                    games: None,
                    apps: Arc::default(),
                    added: 0,
                })
                .unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(!accounts.has_room());
        assert!(
            accounts
                .put(Account {
                    key: key(99),
                    name: None,
                    games: None,
                    apps: Arc::default(),
                    added: 0
                })
                .is_err()
        );
    }
}
