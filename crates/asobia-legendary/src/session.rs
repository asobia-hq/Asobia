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
//! | `TEMP`, `TMP` | `tools/legendary/tmp/run-<random>` | a folder of the run's own, where PyInstaller unpacks itself (and anything else of the run's goes): deleted when the run ends, however it ends |
//! | `PYTHONHOME`, `PYTHONPATH`, `PYTHONSTARTUP`, `LGDRY_WRAPPER`, `LGDRY_WINE_BINARY`, `LGDRY_WINE_PREFIX`, `LGDRY_NO_WINE` | removed | nothing of the user's own Python or launch wrappers reaches it |
//! | `_MEIPASS2`, `_PYI_APPLICATION_HOME_DIR`, `_PYI_ARCHIVE_FILE`, `_PYI_PARENT_PROCESS_LEVEL`, `_PYI_SPLASH_IPC`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, `REQUESTS_CA_BUNDLE`, `CURL_CA_BUNDLE` | removed | another PyInstaller program's state, or someone else's certificates, never reach it |

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use asobia_signin::Code;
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
    /// A sign-in or a sign-out holds the account, or it left the list: nothing of it runs.
    Unavailable,
}

/// Where a sign-in is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInStep {
    /// Asobia waits for the code: its sign-in window is open, or the player signs in in
    /// the browser and pastes the code (the caller's way to get it, [`GetCode`]).
    Waiting,
    /// The code came: legendary signs in with it, then Asobia reads the account's name and
    /// games.
    Reading,
}

/// Why the caller's way to get a code gave none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeError {
    /// The player closed Asobia's sign-in window, or the caller's `stop` said so.
    Cancelled,
    /// The way cannot work here (Asobia's sign-in window cannot open: no WebView2, the
    /// program missing).
    Unavailable,
    /// No code within the time a sign-in has.
    TimedOut,
    /// Another reason (the window program ended without a code).
    Failed,
}

/// The caller's way to get a sign-in code: Asobia's sign-in window, or the player's paste
/// (the daemon's). It is asked once, with the sign-in's `stop`, and gives the code or why
/// not.
pub type GetCode<'a> = &'a dyn Fn(&dyn Fn() -> bool) -> Result<Code, CodeError>;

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
    /// The player closed Asobia's sign-in window, or Asobia was asked to stop.
    Cancelled,
    /// The way to get the code cannot work here ([`CodeError::Unavailable`]: Asobia's
    /// sign-in window cannot open); the browser way still can.
    CodeUnavailable,
    /// Nobody signed in within the time a sign-in has.
    TimedOut,
    /// A sign-in again of a row that is signed in: sign it out first. legendary's `auth`
    /// would test the sign-in there and, finding it stale, let any account in over it.
    AlreadySignedIn,
    /// Epic's servers did not answer.
    Unreachable,
    /// It did not work for another reason.
    Failed,
    /// No room for another account.
    TooMany,
    /// The disk refused (the account's folder).
    Io,
    /// A download, an update or another run of this account is on its way.
    Busy,
    /// Signed in again as another Epic account than the one of this row (its games would
    /// pass to it): refused, and that sign-in forgotten. An account counts as the row's
    /// when it has the row's name, or, under another name (renamed, or a row without a
    /// name), when it owns every game the row installed.
    OtherAccount,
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
    /// Which accounts have runs on their way, and which are held by a sign-in or a
    /// sign-out (nothing else of theirs runs meanwhile).
    marks: Mutex<Marks>,
    prerequisites: Mutex<()>,
    /// Told when a run of the engine changed an account (signed out by legendary, a game
    /// installed or gone): true when which accounts are signed in changed.
    on_change: OnceLock<Box<dyn Fn(bool) + Send + Sync>>,
}

/// See [`Legendary::marks`].
#[derive(Default)]
struct Marks {
    /// One entry per run on its way (an account may have several: an install and a
    /// listing).
    runs: Vec<AccountKey>,
    /// Accounts a sign-in or a sign-out holds.
    held: Vec<AccountKey>,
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
            marks: Mutex::new(Marks::default()),
            prerequisites: Mutex::new(()),
            on_change: OnceLock::new(),
        }
    }

    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// What to call when a run of the engine changed an account (the daemon: the window's
    /// news, and which stores get Download).
    pub fn set_on_change(&self, hook: Box<dyn Fn(bool) + Send + Sync>) {
        let _ = self.on_change.set(hook);
    }

    /// Tells the hook that an account changed.
    pub fn changed(&self, sign_ins: bool) {
        if let Some(hook) = self.on_change.get() {
            hook(sign_ins);
        }
    }

    /// Whether any account is signed in (and the program can run on this system).
    pub fn any_signed_in(&self) -> bool {
        self.tool.pin().is_some() && !self.accounts.signed_in_keys().is_empty()
    }

    /// Whether a run, a sign-in or a sign-out of the account is on its way.
    pub fn is_busy(&self, key: &AccountKey) -> bool {
        let marks = self.marks();
        marks.runs.contains(key) || marks.held.contains(key)
    }

    /// Runs `command` for `account` (or for none: `-V`). See the runner for `on_line` and
    /// `stop`. An account that a sign-in or a sign-out holds, or that is no longer in the
    /// list, does not run ([`RunFailed::Unavailable`]): its folder may be going.
    pub fn run(
        &self,
        account: Option<&AccountKey>,
        command: &Command,
        on_line: &mut dyn FnMut(&str),
        stop: &dyn Fn() -> bool,
    ) -> Result<Ran, RunFailed> {
        // Marked before anything else (the program's check takes a moment): a sign-out
        // that comes meanwhile sees the run and waits.
        let _mark = match account {
            Some(key) => Some(RunMark::take(self, key).ok_or(RunFailed::Unavailable)?),
            None => None,
        };
        self.run_held(account, command, on_line, stop)
    }

    /// [`Legendary::run`] for an account the caller holds already (or for none).
    fn run_held(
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
            Some(key) => {
                // Its config.ini too (no update checks), should it have gone.
                let _ = self.accounts.prepare(key);
                self.accounts.folder(key)
            }
            None => {
                let probe = self.tool.probe_dir();
                let _ = std::fs::create_dir_all(&probe);
                probe
            }
        };
        // A TEMP of the run's own: what it unpacks or leaves there goes with it.
        let temp = self
            .tool
            .temp_dir()
            .join(format!("run-{}", AccountKey::random().as_str()));
        let _ = std::fs::create_dir_all(&temp);
        let _temp = RunTemp(&temp);
        let profile = command.profile();
        let call = Call {
            program,
            args: command.args(),
            env: environment(&folder, &temp),
            current_dir: Some(folder),
            processes: profile.processes,
            memory: profile.memory,
        };
        let result = runner::run(
            self.spawner.as_ref(),
            &call,
            &profile,
            command.stdout_parsed_only(),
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

    /// Signs an account in with a code `code` gets (Asobia's sign-in window, or the
    /// player's paste): a new one, or `again` (an account whose sign-in went). `step` hears
    /// where it is; `stop` cancels it, until the account is kept.
    ///
    /// ```text
    /// hold the account (nothing else of it runs) -> the code (the caller's way)
    ///   -> auth --code <code> (legendary makes and keeps the tokens) -> status (the name) -> again: another Epic account than this one? refused
    ///   -> a new one that is here already? signed in: the new folder goes; signed out:
    ///      the new sign-in moves to it -> list (the games) -> kept
    /// cancelled at any step before it is kept: as if it never began
    /// ```
    pub fn sign_in(
        &self,
        again: Option<&AccountKey>,
        code: GetCode<'_>,
        step: &dyn Fn(SignInStep),
        stop: &dyn Fn() -> bool,
    ) -> Result<SignedIn, SignInError> {
        self.tool.verified().map_err(SignInError::Tool)?;
        let new = again.is_none();
        if new && !self.accounts.has_room() {
            return Err(SignInError::TooMany);
        }
        let key = again.cloned().unwrap_or_else(AccountKey::random);
        let _hold = Hold::take(self, &key).ok_or(SignInError::Busy)?;
        let before = self.accounts.get(&key);
        if !new && before.is_none() {
            return Err(SignInError::Failed);
        }
        // A sign-in again is for a row that is signed out: over a sign-in that is there,
        // legendary would test it and, finding it stale, let any account in.
        if !new && self.accounts.signed_in(&key) {
            return Err(SignInError::AlreadySignedIn);
        }
        // A new account's folder carries the mark that its missing list is "no games".
        let prepared = if new {
            self.accounts.prepare_new(&key)
        } else {
            self.accounts.prepare(&key)
        };
        prepared.map_err(|_| SignInError::Io)?;
        // What is not kept goes: a new folder whole; in a row (signed out before), the
        // sign-in legendary left there, whoever it is.
        let undo = |e: SignInError| {
            if new {
                self.remove_new_folder(&key);
            } else {
                let _ = self.accounts.forget_credentials(&key);
            }
            Err(e)
        };
        step(SignInStep::Waiting);
        let code = match code(stop) {
            Ok(code) => code,
            Err(CodeError::Cancelled) => return undo(SignInError::Cancelled),
            Err(CodeError::Unavailable) => return undo(SignInError::CodeUnavailable),
            Err(CodeError::TimedOut) => return undo(SignInError::TimedOut),
            Err(CodeError::Failed) => return undo(SignInError::Failed),
        };
        if stop() {
            return undo(SignInError::Cancelled);
        }
        step(SignInStep::Reading);
        let mut telling = None;
        let result = self.run_held(
            Some(&key),
            &Command::SignInCode { code },
            &mut |line| {
                if let Line::Failure(f) = output::read(line, false)
                    && matches!(telling, None | Some(Failure::Other))
                {
                    telling = Some(f);
                }
            },
            stop,
        );
        match result {
            Err(RunFailed::Tool(e)) => return undo(SignInError::Tool(e)),
            Err(RunFailed::Run(RunError::Stopped)) => return undo(SignInError::Cancelled),
            Err(RunFailed::Run(RunError::TimedOut)) => return undo(SignInError::TimedOut),
            Err(_) => return undo(SignInError::Failed),
            // legendary 0.21.1 ends `auth` with 0 when the code was refused too (it logs
            // "Login attempt failed"): only its token file says it signed in.
            Ok(ran) if ran.code != 0 || !self.accounts.signed_in(&key) => {
                return undo(match telling {
                    Some(Failure::Unreachable) => SignInError::Unreachable,
                    _ => SignInError::Failed,
                });
            }
            Ok(_) => {}
        }
        let name = self
            .run_held(Some(&key), &Command::Status, &mut |_| {}, stop)
            .ok()
            .filter(|ran| ran.code == 0)
            .and_then(|ran| output::status(&ran.stdout))
            .and_then(|s| s.name);
        if stop() {
            return undo(SignInError::Cancelled);
        }
        // Without the name nobody can tell which account signed in: not kept.
        let Some(name) = name else {
            return undo(SignInError::Failed);
        };
        let mut listing = None;
        // A row signed in again under another name (or a row without one): the row's
        // games would pass to this account. The same account renamed still owns every
        // game the row installed; any other is refused.
        if let Some(before) = &before
            && before.name.as_deref() != Some(name.as_str())
        {
            let listed = self.list_games(&key, stop);
            if stop() {
                return undo(SignInError::Cancelled);
            }
            let Some(listed) = listed else {
                return undo(SignInError::Failed);
            };
            let same = self.accounts.installed(&key).is_some_and(|games| {
                !games.is_empty() && games.iter().all(|g| listed.apps.contains(g))
            });
            if !same {
                return undo(SignInError::OtherAccount);
            }
            listing = Some(listed);
        }
        if new
            && let Some(old) = self
                .accounts
                .list()
                .into_iter()
                .find(|a| a.key != key && a.name.as_deref() == Some(name.as_str()))
        {
            return self.found_again(&key, old, &name);
        }
        let listing = match listing {
            Some(listing) => Some(listing),
            None => self.list_games(&key, stop),
        };
        if stop() {
            return undo(SignInError::Cancelled);
        }
        let games = listing.as_ref().map(|l| l.games);
        let account = Account {
            key: key.clone(),
            name: Some(name),
            games: games.or_else(|| before.as_ref().and_then(|a| a.games)),
            apps: listing.map_or_else(
                || {
                    before
                        .as_ref()
                        .map(|a| Arc::clone(&a.apps))
                        .unwrap_or_default()
                },
                |l| l.apps.into(),
            ),
            added: before.as_ref().map_or_else(now, |a| a.added),
        };
        let kept_name = account.name.clone();
        let kept_games = account.games;
        if self.accounts.put(account).is_err() {
            return undo(SignInError::Io);
        }
        Ok(SignedIn {
            installed: count(self.accounts.installed(&key).map_or(0, |g| g.len())),
            key,
            name: kept_name,
            games: kept_games,
            already: false,
        })
    }

    /// `list --json` of an account the caller holds: how many games it owns, and which.
    fn list_games(&self, key: &AccountKey, stop: &dyn Fn() -> bool) -> Option<output::Listing> {
        self.run_held(Some(key), &Command::List, &mut |_| {}, stop)
            .ok()
            .filter(|ran| ran.code == 0)
            .and_then(|ran| output::listing(&ran.stdout))
    }

    /// A new sign-in of an account that is in the list already (`old`): signed in, the
    /// new folder goes; signed out (it kept its games), the new sign-in moves to it, so
    /// one account has one row and keeps what it installed.
    fn found_again(
        &self,
        new_key: &AccountKey,
        old: Account,
        name: &str,
    ) -> Result<SignedIn, SignInError> {
        if !self.accounts.signed_in(&old.key) {
            let Some(_held) = Hold::take(self, &old.key) else {
                self.remove_new_folder(new_key);
                return Err(SignInError::Busy);
            };
            if self.accounts.move_credentials(new_key, &old.key).is_err() {
                self.remove_new_folder(new_key);
                return Err(SignInError::Io);
            }
        }
        self.remove_new_folder(new_key);
        Ok(SignedIn {
            installed: count(self.accounts.installed(&old.key).map_or(0, |g| g.len())),
            key: old.key,
            name: Some(name.to_owned()),
            games: old.games,
            already: true,
        })
    }

    /// Deletes the folder of a sign-in that is not kept. legendary's processes were just
    /// ended and may still hold files there for a moment: it tries for up to two seconds.
    fn remove_new_folder(&self, key: &AccountKey) {
        for _ in 0..20 {
            if self.accounts.remove_folder(key).is_ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        (self.log)("legendary: the folder of a sign-in that was not kept stayed");
    }

    /// Signs an account out: legendary forgets its tokens (`auth --delete`), and Asobia
    /// deletes the token file if it stayed. An account with games legendary installed
    /// stays in the list, signed out (its games keep their owner), and so does one whose
    /// list of installed games cannot be read, and any account while `keep` (a download
    /// of the store is on its way: legendary's data to go on with may be in the folder);
    /// any other goes with its folder.
    pub fn sign_out(&self, key: &AccountKey, keep: bool) -> Result<(), SignOutError> {
        if self.accounts.get(key).is_none() {
            return Err(SignOutError::Unknown);
        }
        let _hold = Hold::take(self, key).ok_or(SignOutError::Busy)?;
        // Without the program (it went, or is not the pinned one) the file goes all the
        // same.
        let _ = self.run_held(Some(key), &Command::SignOut, &mut |_| {}, &|| false);
        self.accounts
            .forget_credentials(key)
            .map_err(|_| SignOutError::Io)?;
        if !keep
            && self
                .accounts
                .installed(key)
                .is_some_and(|games| games.is_empty())
        {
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

    fn marks(&self) -> MutexGuard<'_, Marks> {
        self.marks.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// A run of an account on its way; gone with it.
struct RunMark<'a> {
    owner: &'a Legendary,
    key: AccountKey,
}

impl<'a> RunMark<'a> {
    /// `None` while a sign-in or a sign-out holds the account, or once it left the list.
    fn take(owner: &'a Legendary, key: &AccountKey) -> Option<Self> {
        let mut marks = owner.marks();
        if marks.held.contains(key) || owner.accounts.get(key).is_none() {
            return None;
        }
        marks.runs.push(key.clone());
        Some(Self {
            owner,
            key: key.clone(),
        })
    }
}

impl Drop for RunMark<'_> {
    fn drop(&mut self) {
        let mut marks = self.owner.marks();
        if let Some(at) = marks.runs.iter().position(|k| k == &self.key) {
            marks.runs.swap_remove(at);
        }
    }
}

/// An account a sign-in or a sign-out holds: no other run of it starts meanwhile, and it
/// is taken only while none is on its way. Gone with it.
struct Hold<'a> {
    owner: &'a Legendary,
    key: AccountKey,
}

impl<'a> Hold<'a> {
    fn take(owner: &'a Legendary, key: &AccountKey) -> Option<Self> {
        let mut marks = owner.marks();
        if marks.runs.contains(key) || marks.held.contains(key) {
            return None;
        }
        marks.held.push(key.clone());
        Some(Self {
            owner,
            key: key.clone(),
        })
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        let mut marks = self.owner.marks();
        if let Some(at) = marks.held.iter().position(|k| k == &self.key) {
            marks.held.swap_remove(at);
        }
    }
}

/// The run's own TEMP folder; deleted when the run ended. legendary's processes were just
/// ended and may still hold files there for a moment: tried for up to two seconds.
struct RunTemp<'a>(&'a Path);

impl Drop for RunTemp<'_> {
    fn drop(&mut self) {
        for _ in 0..20 {
            match std::fs::remove_dir_all(self.0) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                _ => return,
            }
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
        drop("_MEIPASS2"),
        drop("_PYI_APPLICATION_HOME_DIR"),
        drop("_PYI_ARCHIVE_FILE"),
        drop("_PYI_PARENT_PROCESS_LEVEL"),
        drop("_PYI_SPLASH_IPC"),
        drop("SSL_CERT_FILE"),
        drop("SSL_CERT_DIR"),
        drop("REQUESTS_CA_BUNDLE"),
        drop("CURL_CA_BUNDLE"),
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
