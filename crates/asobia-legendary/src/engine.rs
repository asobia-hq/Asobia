//! [`LegendaryEngine`]: Asobia's install engine for Epic games, with legendary behind it.
//!
//! ```text
//! can(epic game, install)  -> a plain app name, an account signed in, a folder for games
//! can(epic game, other)    -> the account whose legendary folder lists the game (its owner)
//! run(install)             -> each signed-in account in turn, oldest first, until one owns it
//!                             ("not in its list", a sign-in that no longer works, an account
//!                             held by a sign-in or a sign-out -> the next; none: signed_out
//!                             if a sign-in went, else not_owned)
//! run(update/repair/uninstall) -> the owner account only; no account lists the game (every
//!                             list read): an uninstall reached its goal (finished), an update
//!                             or a repair has nothing to work on (install.not_installed)
//! folder, disk                -> the game's `install_path` in its owner's installed.json
//! progress                 -> Download size x Progress share (else bytes downloaded); going
//!                             on from an earlier run ("Skipping ... resume data"), plus the
//!                             bytes that run did (legendary counts only what is left)
//! uninstall                -> files it could not delete: install.files_left, the engine no
//!                             longer has the game (legendary forgot it), the folder named
//! after a run              -> an account that changed (signed out by legendary, a game in or
//!                             out of its list): Legendary::changed
//! stop (pause, a game, cancel) -> the process tree ends; what it downloaded stays and the
//!                             next run goes on from legendary's own resume file
//! network switch off       -> nothing that goes online starts; a run online ends:
//!                             install.network_off (retryable)
//! untouched (Q9)           -> a failure before any sign of work (a line that legendary
//!                             began, the sizes, progress, resume data) changed no file:
//!                             Failure::untouched, whatever its kind; after one, never
//! ```

use std::sync::Arc;

use asobia_install::{Control, Failure, InstallEngine, RunEnd, Target, Verb, Work, kinds};

use crate::command::Command;
use crate::ids::{AccountKey, AppName, BasePath};
use crate::output::{self, Failure as Said, Line, Tally};
use crate::runner::RunError;
use crate::session::{Legendary, Prerequisite, RunFailed};

/// The engine's id: the owner of what it installed.
pub const ENGINE_ID: &str = "legendary";

/// The provider whose games it downloads.
pub const PROVIDER: &str = "epic";

/// See the module docs.
pub struct LegendaryEngine {
    core: Arc<Legendary>,
    /// Where new games go; `None`: no install (the others still work).
    base: Option<BasePath>,
    /// The network switch: true while Asobia may go online.
    online: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl LegendaryEngine {
    pub fn new(
        core: Arc<Legendary>,
        base: Option<BasePath>,
        online: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self { core, base, online }
    }

    pub fn core(&self) -> &Arc<Legendary> {
        &self.core
    }

    /// The accounts a verb of `app` runs through, in order.
    fn accounts_for(&self, app: &AppName, verb: Verb) -> Vec<AccountKey> {
        let accounts = self.core.accounts();
        match verb {
            Verb::Install => accounts.signed_in_keys(),
            _ => accounts.owner_of(app).into_iter().collect(),
        }
    }

    fn command(&self, app: &AppName, verb: Verb) -> Option<Command> {
        let app = app.clone();
        Some(match verb {
            Verb::Install => Command::Install {
                app,
                base: self.base.clone()?,
            },
            Verb::Update => Command::Update { app },
            Verb::Repair => Command::Repair { app },
            Verb::Uninstall => Command::Uninstall { app },
        })
    }

    /// One run for one account. `resume_from`: the bytes an earlier run of the job did.
    /// `began` turns true at the first sign that legendary began its work on the game
    /// ([`Line::Began`], the sizes, progress, resume data): from then on a failure may have
    /// changed files; before it, none did ([`Failure::untouched`]).
    fn run_once(
        &self,
        key: &AccountKey,
        app: &AppName,
        command: &Command,
        resume_from: u64,
        control: &dyn Control,
        began: &mut bool,
    ) -> Once {
        let online_needed = command.profile().online;
        let mut tally = Tally::default();
        let mut resumed = false;
        let mut listing = false;
        let mut prerequisites: Vec<Prerequisite> = Vec::new();
        let mut said: Option<Said> = None;
        let mut files_left = false;
        let mut done = false;
        if online_needed {
            control.progress(resume_from, None);
        }
        // Read before an uninstall forgets it: the folder files may stay in.
        let folder = match command {
            Command::Uninstall { .. } => self
                .game_folder(app)
                .map(|f| f.as_path().display().to_string()),
            _ => None,
        };
        let before = self.account_now(key);
        let result = self.core.run(
            Some(key),
            command,
            &mut |text| {
                let line = output::read(text, listing);
                if matches!(
                    line,
                    Line::Began
                        | Line::InstallSize(_)
                        | Line::DownloadSize(_)
                        | Line::Progress(_)
                        | Line::Downloaded(_)
                        | Line::Resumed
                        | Line::PrerequisitesFollow
                        | Line::Done
                ) {
                    *began = true;
                }
                // The components follow their announcement on the standard output, one per
                // line; a line of the log between them (the other output) changes nothing.
                match &line {
                    Line::PrerequisitesFollow => listing = true,
                    Line::Prerequisite { name, command } => prerequisites.push(Prerequisite {
                        name: name.clone(),
                        command: command.clone(),
                    }),
                    _ if output::split(text).is_none() => listing = false,
                    _ => {}
                }
                match line {
                    Line::Failure(Said::FilesLeft) => files_left = true,
                    // The first failure that says what went wrong, else the first at all.
                    Line::Failure(f) => {
                        if matches!(said, None | Some(Said::Other)) {
                            said = Some(f);
                        }
                    }
                    Line::Done => done = true,
                    Line::Resumed => resumed = true,
                    other => {
                        if tally.take(&other) {
                            let (bytes, total) = tally.bytes();
                            // Going on from an earlier run, legendary counts only what is
                            // left (its sizes and share start again from nothing).
                            let offset = if resumed { resume_from } else { 0 };
                            control.progress(
                                bytes.saturating_add(offset),
                                total.map(|t| t.saturating_add(offset)),
                            );
                        }
                    }
                }
            },
            &|| control.stop().is_some() || (online_needed && !(self.online)()),
        );
        if self.account_now(key) != before {
            let sign_ins = before.0 != self.core.accounts().signed_in(key);
            self.core.changed(sign_ins);
        }
        let uninstall = matches!(command, Command::Uninstall { .. });
        // Whether the failure may have changed files: only once legendary began its work.
        let fail = failure_of(*began);
        match result {
            Err(RunFailed::Run(RunError::Stopped)) => {
                if online_needed && !(self.online)() {
                    Once::Failed(fail(kinds::NETWORK_OFF, true))
                } else {
                    Once::Stopped
                }
            }
            Err(RunFailed::Unavailable) => Once::Unavailable,
            // The program was never started.
            Err(RunFailed::Tool(_)) => Once::Failed(Failure::untouched(kinds::FAILED, false)),
            Err(RunFailed::Run(_)) => Once::Failed(fail(kinds::FAILED, true)),
            // legendary forgets a game whose files it could not all delete, and ends well:
            // the engine no longer has it, and the window names the folder that stayed.
            Ok(ran) if uninstall && ran.code == 0 && files_left => {
                self.core.keep_prerequisites(app, &[]);
                Once::Failed(Failure::gone(kinds::FILES_LEFT, folder))
            }
            // An uninstall that said what went wrong did not go well, whatever it printed
            // after (legendary 0.21.1 ends `not installed` with 0).
            Ok(ran) if ran.code == 0 && (said.is_none() || (done && !uninstall)) => {
                if !prerequisites.is_empty() || uninstall {
                    self.core.keep_prerequisites(app, &prerequisites);
                }
                Once::Finished
            }
            Ok(_) => match said.unwrap_or(Said::Other) {
                // legendary's refusals before its work give way to the next account; after
                // it began (a sign-in that went mid-download), they are failures of the run.
                Said::NotOwned if !*began => Once::NotOwned,
                Said::NotOwned => Once::Failed(fail(kinds::NOT_OWNED, false)),
                Said::SignedOut if !*began => Once::SignedOut,
                Said::SignedOut => Once::Failed(fail(kinds::SIGNED_OUT, false)),
                Said::NoSpace => Once::Failed(fail(kinds::NO_SPACE, false)),
                Said::CannotWrite => Once::Failed(fail(kinds::CANNOT_WRITE, false)),
                Said::Unreachable => Once::Failed(fail(kinds::UNREACHABLE, true)),
                Said::NotInstalled => Once::Failed(fail(kinds::FAILED, false)),
                Said::FilesLeft => Once::Failed(fail(kinds::FILES_LEFT, false)),
                Said::Aborted | Said::Other => Once::Failed(fail(kinds::FAILED, true)),
            },
        }
    }

    /// The folder legendary keeps for a game it installed, when it is a plain absolute one.
    fn game_folder(&self, app: &AppName) -> Option<BasePath> {
        let accounts = self.core.accounts();
        let key = accounts.owner_of(app)?;
        let path = accounts.install_path(&key, app)?;
        BasePath::new(std::path::Path::new(&path))
    }

    /// What the window shows of an account: signed in, and the games installed for it.
    fn account_now(&self, key: &AccountKey) -> (bool, Option<Vec<AppName>>) {
        let accounts = self.core.accounts();
        (accounts.signed_in(key), accounts.installed(key))
    }
}

/// How a failure is made once a run ended: [`Failure::untouched`] while legendary had not
/// begun its work on the game (nothing of it changed), [`Failure::new`] after.
fn failure_of(began: bool) -> fn(&str, bool) -> Failure {
    if began {
        Failure::new
    } else {
        Failure::untouched
    }
}

enum Once {
    Finished,
    Stopped,
    /// This account does not own the game: the next one may.
    NotOwned,
    /// This account's sign-in does not work (any more): the next one may own the game.
    SignedOut,
    /// A sign-in or a sign-out holds this account: the next one may.
    Unavailable,
    Failed(Failure),
}

impl InstallEngine for LegendaryEngine {
    fn id(&self) -> &str {
        ENGINE_ID
    }

    /// Epic, once an account is signed in: before that, Epic games have no Download.
    fn stores(&self) -> Vec<String> {
        if self.core.any_signed_in() {
            vec![PROVIDER.to_owned()]
        } else {
            Vec::new()
        }
    }

    /// Epic, while no account is signed in (and legendary is pinned for this system).
    fn stores_after_sign_in(&self) -> Vec<String> {
        if self.core.tool().pin().is_some() && !self.core.any_signed_in() {
            vec![PROVIDER.to_owned()]
        } else {
            Vec::new()
        }
    }

    fn can(&self, target: &Target, verb: Verb) -> bool {
        let Some(app) = AppName::new(&target.external_id) else {
            return false;
        };
        if target.provider != PROVIDER || self.core.tool().pin().is_none() {
            return false;
        }
        match verb {
            Verb::Install => self.base.is_some() && self.core.any_signed_in(),
            _ => !self.accounts_for(&app, verb).is_empty(),
        }
    }

    /// The disk of the game's own folder when legendary installed it, else of the folder
    /// new games go to.
    fn disk(&self, target: &Target) -> String {
        let installed = AppName::new(&target.external_id)
            .filter(|_| target.provider == PROVIDER)
            .and_then(|app| self.game_folder(&app));
        installed
            .as_ref()
            .or(self.base.as_ref())
            .map_or_else(|| "?".to_owned(), BasePath::disk)
    }

    fn folder(&self, target: &Target) -> Option<std::path::PathBuf> {
        if target.provider != PROVIDER {
            return None;
        }
        let app = AppName::new(&target.external_id)?;
        self.game_folder(&app).map(|f| f.as_path().to_path_buf())
    }

    /// Every account's list of installed games was read and none names the game.
    fn forgot(&self, target: &Target) -> bool {
        let Some(app) = AppName::new(&target.external_id) else {
            return false;
        };
        let accounts = self.core.accounts();
        target.provider == PROVIDER
            && accounts.all_lists_readable()
            && accounts.owner_of(&app).is_none()
    }

    /// Every failure before legendary began its work is [`Failure::untouched`] (no file of
    /// the game changed): nothing to work on, the network switch off, the program missing,
    /// every account refused by legendary before it starts (not in its list, its sign-in
    /// gone) or held by a sign-in or a sign-out, and any failure of a run that showed no
    /// sign of work yet (a network error, a crash at once). Once a run began, none is.
    fn run(&self, work: &Work, control: &dyn Control) -> Result<RunEnd, Failure> {
        let Some(app) = AppName::new(&work.target.external_id) else {
            return Err(Failure::untouched(kinds::FAILED, false));
        };
        let Some(command) = self.command(&app, work.verb) else {
            return Err(Failure::untouched(kinds::CANNOT_WRITE, false));
        };
        let accounts = self.accounts_for(&app, work.verb);
        if accounts.is_empty() {
            return Err(match work.verb {
                Verb::Install => Failure::untouched(kinds::SIGNED_OUT, false),
                // Every list was read and none names the game (a run whose end the queue
                // never heard, before a restart; or no account is left at all): nothing is
                // left to delete.
                Verb::Uninstall if self.core.accounts().all_lists_readable() => {
                    return Ok(RunEnd::Finished);
                }
                Verb::Update | Verb::Repair if self.core.accounts().all_lists_readable() => {
                    Failure::untouched(kinds::NOT_INSTALLED, false)
                }
                // A list that cannot be read is not "not there": try again later.
                _ => Failure::untouched(kinds::FAILED, true),
            });
        }
        // An account that does not own the game, whose sign-in no longer works or that a
        // sign-in or sign-out holds gives way to the next; any other failure (the disk, the
        // network) would be the same for every account.
        let mut signed_out = false;
        let mut unavailable = false;
        let mut began = false;
        for key in &accounts {
            if command.profile().online && !(self.online)() {
                return Err(failure_of(began)(kinds::NETWORK_OFF, true));
            }
            match self.run_once(key, &app, &command, work.resume_from, control, &mut began) {
                Once::Finished => return Ok(RunEnd::Finished),
                Once::Stopped => return Ok(RunEnd::Stopped),
                Once::Failed(failure) => return Err(failure),
                Once::NotOwned => {}
                Once::SignedOut => signed_out = true,
                Once::Unavailable => unavailable = true,
            }
        }
        // The account whose sign-in went may be the one that owns it. Each account was
        // refused before legendary began (it checks the sign-in and the list first).
        let fail = failure_of(began);
        if signed_out {
            Err(fail(kinds::SIGNED_OUT, false))
        } else if unavailable {
            Err(fail(kinds::FAILED, true))
        } else {
            Err(fail(kinds::NOT_OWNED, false))
        }
    }
}
