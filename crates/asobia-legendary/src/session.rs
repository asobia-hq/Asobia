//! [`Legendary`]: the one place that runs legendary. It checks the program, builds the
//! environment of a run, marks the account busy while it runs, logs the command's name,
//! exit code and time (and nothing else), and does the steps of a sign-in and a
//! sign-out.
//!
//! **The environment of a run:** Asobia's own, with
//!
//! | Variable | Value | Why |
//! |---|---|---|
//! | `LEGENDARY_CONFIG_PATH` | the account's folder | one sign-in per account; never the user's own `~/.config/legendary` (Heroic's, or the user's own legendary) |
//! | `XDG_CONFIG_HOME` | removed | legendary takes it when the first is missing |
//! | `PYTHONIOENCODING` | `utf-8` | names of games in any language |
//! | `PYTHONUNBUFFERED` | `1` | progress lines as they come |
//! | `TEMP`, `TMP` | `tools/legendary/tmp` | where PyInstaller unpacks itself, cleared at start |
//! | `PYTHONHOME`, `PYTHONPATH`, `PYTHONSTARTUP`, `LGDRY_WRAPPER`, `LGDRY_WINE_BINARY`, `LGDRY_WINE_PREFIX`, `LGDRY_NO_WINE` | removed | nothing of the user's own Python or launch wrappers reaches it |

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

use crate::accounts::{Account, Accounts};
use crate::command::Command;
use crate::ids::{AccountKey, AppName};
use crate::output::{self, Failure, Line};
use crate::runner::{self, Call, Ran, RunError, Spawner};
use crate::tool::{Tool, ToolError};

/// Why a run did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunFailed {
    /// The program cannot run (not there, not the pinned one, nothing pinned).
    Tool(ToolError),
    Run(RunError),
}

/// Where a sign-in is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInStep {
    /// legendary's sign-in window is open: the user signs in on Epic's page there.
    Waiting,
    /// Signed in; Asobia reads the account's name and games.
    Reading,
}

/// A sign-in that worked.
#[derive(Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub key: AccountKey,
    pub name: Option<String>,
    /// Games the account owns, when the listing worked.
    pub games: Option<u32>,
    /// Games legendary installed for it.
    pub installed: u32,
    /// The account was there already (signed in again in a new folder, which went): its
    /// key is the one it had.
    pub already: bool,
}

impl std::fmt::Debug for SignedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignedIn")
            .field("key", &self.key)
            .field("games", &self.games)
            .field("installed", &self.installed)
            .field("already", &self.already)
            .finish()
    }
}

/// Why a sign-in did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInError {
    Tool(ToolError),
    /// The user closed legendary's window, or Asobia was asked to stop.
    Cancelled,
    /// Nobody signed in within the time a sign-in has.
    TimedOut,
    /// Epic's servers did not answer.
    Unreachable,
    /// It did not work for another reason.
    Failed,
    /// No room for another account.
    TooMany,
    /// The disk refused (the account's folder).
    Io,
}

/// Why a sign-out was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignOutError {
    Unknown,
    /// A download, an update or another run of this account is on its way.
    Busy,
    Io,
}

/// A Windows component a game lists (kept for later: Asobia does not run them yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prerequisite {
    pub name: String,
    pub command: String,
}

/// The file of the components games listed.
pub const PREREQUISITES_FILE: &str = "prerequisites.json";

/// See the module docs.
pub struct Legendary {
    tool: Tool,
    accounts: Accounts,
    spawner: Arc<dyn Spawner>,
    log: Box<dyn Fn(&str) + Send + Sync>,
    /// Accounts with a run on its way.
    busy: Mutex<Vec<AccountKey>>,
    prerequisites: Mutex<()>,
}

impl Legendary {
    /// legendary for the data folder `data_dir`: its accounts under `<data>/epic`.
    pub fn new(
        data_dir: &Path,
        tool: Tool,
        spawner: Arc<dyn Spawner>,
        log: Box<dyn Fn(&str) + Send + Sync>,
    ) -> Self {
        Self {
            tool,
            accounts: Accounts::open(&data_dir.join("epic")),
            spawner,
            log,
            busy: Mutex::new(Vec::new()),
            prerequisites: Mutex::new(()),
        }
    }

    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// Whether any account is signed in (and the program can run on this system).
    pub fn any_signed_in(&self) -> bool {
        self.tool.pin().is_some() && !self.accounts.signed_in_keys().is_empty()
    }

    /// Whether a run of the account is on its way.
    pub fn is_busy(&self, key: &AccountKey) -> bool {
        self.busy().contains(key)
    }

    /// Runs `command` for `account` (or for none: `-V`). See the runner for `on_line` and
    /// `stop`.
    pub fn run(
        &self,
        account: Option<&AccountKey>,
        command: &Command,
        on_line: &mut dyn FnMut(&str),
        stop: &dyn Fn() -> bool,
    ) -> Result<Ran, RunFailed> {
        let program = match self.tool.verified() {
            Ok(program) => program,
            Err(e) => {
                (self.log)(&format!(
                    "legendary: {} not run: the program is {}",
                    command.name(),
                    e.key()
                ));
                return Err(RunFailed::Tool(e));
            }
        };
        let folder = match account {
            Some(key) => self.accounts.folder(key),
            None => self.tool.probe_dir(),
        };
        let temp = self.tool.temp_dir();
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::create_dir_all(&temp);
        let profile = command.profile();
        let call = Call {
            program,
            args: command.args(),
            env: environment(&folder, &temp),
            current_dir: Some(folder),
            processes: profile.processes,
            memory: profile.memory,
        };
        let _busy = account.map(|key| Busy::mark(self, key));
        let result = runner::run(
            self.spawner.as_ref(),
            &call,
            &profile,
            command.stdout_is_secret(),
            on_line,
            stop,
        );
        match &result {
            Ok(ran) => (self.log)(&format!(
                "legendary: {} ended {} in {} ms",
                command.name(),
                ran.code,
                ran.elapsed.as_millis()
            )),
            Err(e) => (self.log)(&format!("legendary: {} {}", command.name(), e.key())),
        }
        result.map_err(RunFailed::Run)
    }

    /// Signs an account in through legendary's own window: a new one, or `again` (an
    /// account whose sign-in went). `step` hears where it is; `stop` cancels it.
    pub fn sign_in(
        &self,
        again: Option<&AccountKey>,
        step: &dyn Fn(SignInStep),
        stop: &dyn Fn() -> bool,
    ) -> Result<SignedIn, SignInError> {
        self.tool.verified().map_err(SignInError::Tool)?;
        let new = again.is_none();
        if new && !self.accounts.has_room() {
            return Err(SignInError::TooMany);
        }
        let key = again.cloned().unwrap_or_else(AccountKey::random);
        self.accounts.prepare(&key).map_err(|_| SignInError::Io)?;
        let undo = |e: SignInError| {
            if new {
                let _ = self.accounts.remove_folder(&key);
            }
            Err(e)
        };
        step(SignInStep::Waiting);
        let mut failure = None;
        let result = self.run(
            Some(&key),
            &Command::SignIn,
            &mut |line| {
                if let Line::Failure(f) = output::read(line, false)
                    && matches!(failure, None | Some(Failure::Other))
                {
                    failure = Some(f);
                }
            },
            stop,
        );
        match result {
            Err(RunFailed::Tool(e)) => return undo(SignInError::Tool(e)),
            Err(RunFailed::Run(RunError::Stopped)) => return undo(SignInError::Cancelled),
            Err(RunFailed::Run(RunError::TimedOut)) => return undo(SignInError::TimedOut),
            Err(RunFailed::Run(_)) => return undo(SignInError::Failed),
            Ok(ran) if ran.code != 0 || !self.accounts.signed_in(&key) => {
                return undo(match failure {
                    Some(Failure::Unreachable) => SignInError::Unreachable,
                    // legendary's window closed without a sign-in.
                    _ if ran.code != 0 && failure.is_none() => SignInError::Cancelled,
                    _ => SignInError::Failed,
                });
            }
            Ok(_) => {}
        }
        step(SignInStep::Reading);
        let name = self
            .run(Some(&key), &Command::Status, &mut |_| {}, stop)
            .ok()
            .filter(|ran| ran.code == 0)
            .and_then(|ran| output::status(&ran.stdout))
            .and_then(|s| s.name);
        // The same account signed in twice: the new folder goes, the old one stays.
        if new
            && let Some(name) = &name
            && let Some(old) = self.accounts.list().into_iter().find(|a| {
                a.key != key && a.name.as_ref() == Some(name) && self.accounts.signed_in(&a.key)
            })
        {
            let _ = self.accounts.remove_folder(&key);
            return Ok(SignedIn {
                installed: count(self.accounts.installed(&old.key).len()),
                key: old.key,
                name: Some(name.clone()),
                games: old.games,
                already: true,
            });
        }
        let games = self
            .run(Some(&key), &Command::List, &mut |_| {}, stop)
            .ok()
            .filter(|ran| ran.code == 0)
            .and_then(|ran| output::games_listed(&ran.stdout));
        let added = self.accounts.get(&key).map_or_else(now, |a| a.added);
        let account = Account {
            key: key.clone(),
            name: name.clone(),
            games,
            added,
        };
        if self.accounts.put(account).is_err() {
            return undo(SignInError::Io);
        }
        Ok(SignedIn {
            installed: count(self.accounts.installed(&key).len()),
            key,
            name,
            games,
            already: false,
        })
    }

    /// Signs an account out: legendary forgets its tokens (`auth --delete`), and Asobia
    /// deletes the token file if it stayed. An account with games legendary installed
    /// stays in the list, signed out (its games keep their owner); any other goes with
    /// its folder.
    pub fn sign_out(&self, key: &AccountKey) -> Result<(), SignOutError> {
        if self.accounts.get(key).is_none() {
            return Err(SignOutError::Unknown);
        }
        if self.is_busy(key) {
            return Err(SignOutError::Busy);
        }
        // Without the program (it went, or is not the pinned one) the file goes all the
        // same.
        let _ = self.run(Some(key), &Command::SignOut, &mut |_| {}, &|| false);
        self.accounts
            .forget_credentials(key)
            .map_err(|_| SignOutError::Io)?;
        if self.accounts.installed(key).is_empty() {
            self.accounts.remove(key).map_err(|_| SignOutError::Io)?;
        }
        Ok(())
    }

    /// Keeps the Windows components a game listed, for the day Asobia offers to install
    /// them (with Windows' own administrator prompt).
    pub fn keep_prerequisites(&self, app: &AppName, list: &[Prerequisite]) {
        let _held = self.prerequisites.lock().unwrap_or_else(|p| p.into_inner());
        let path = self.accounts.root().join(PREREQUISITES_FILE);
        let mut all: BTreeMap<String, Vec<Prerequisite>> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if list.is_empty() {
            all.remove(app.as_str());
        } else {
            all.insert(
                app.as_str().to_owned(),
                list.iter().take(32).cloned().collect(),
            );
        }
        while all.len() > 4096 {
            all.pop_first();
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&all) {
            let _ = std::fs::create_dir_all(self.accounts.root());
            let _ = crate::accounts::write_whole(&path, &bytes);
        }
    }

    /// The components kept for `app`.
    pub fn prerequisites(&self, app: &AppName) -> Vec<Prerequisite> {
        let _held = self.prerequisites.lock().unwrap_or_else(|p| p.into_inner());
        let path = self.accounts.root().join(PREREQUISITES_FILE);
        std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, Vec<Prerequisite>>>(&b).ok())
            .and_then(|mut all| all.remove(app.as_str()))
            .unwrap_or_default()
    }

    fn busy(&self) -> MutexGuard<'_, Vec<AccountKey>> {
        self.busy.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// An account marked busy while a run of it is on its way.
struct Busy<'a> {
    owner: &'a Legendary,
    key: AccountKey,
}

impl<'a> Busy<'a> {
    fn mark(owner: &'a Legendary, key: &AccountKey) -> Self {
        owner.busy().push(key.clone());
        Self {
            owner,
            key: key.clone(),
        }
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        let mut busy = self.owner.busy();
        if let Some(at) = busy.iter().position(|k| k == &self.key) {
            busy.swap_remove(at);
        }
    }
}

/// The environment changes of a run; see the module docs.
pub fn environment(folder: &Path, temp: &Path) -> Vec<(OsString, Option<OsString>)> {
    let set = |k: &str, v: OsString| (OsString::from(k), Some(v));
    let drop = |k: &str| (OsString::from(k), None);
    vec![
        set("LEGENDARY_CONFIG_PATH", folder.as_os_str().to_owned()),
        drop("XDG_CONFIG_HOME"),
        set("PYTHONIOENCODING", "utf-8".into()),
        set("PYTHONUNBUFFERED", "1".into()),
        set("TEMP", temp.as_os_str().to_owned()),
        set("TMP", temp.as_os_str().to_owned()),
        drop("PYTHONHOME"),
        drop("PYTHONPATH"),
        drop("PYTHONSTARTUP"),
        drop("LGDRY_WRAPPER"),
        drop("LGDRY_WINE_BINARY"),
        drop("LGDRY_WINE_PREFIX"),
        drop("LGDRY_NO_WINE"),
    ]
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
