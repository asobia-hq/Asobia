//! [`LegendaryEngine`]: Asobia's install engine for Epic games, with legendary behind it.
//!
//! ```text
//! can(epic game, install)  -> a plain app name, an account signed in, a folder for games
//! can(epic game, other)    -> the account whose legendary folder lists the game (its owner)
//! run(install)             -> each signed-in account in turn, oldest first, until one owns it
//!                             ("not in its list" -> the next; none -> install.not_owned)
//! run(update/repair/uninstall) -> the owner account only
//! progress                 -> Download size x Progress share (else bytes downloaded)
//! stop (pause, a game, cancel) -> the process tree ends; what it downloaded stays and the
//!                             next run goes on from legendary's own resume file
//! network switch off       -> nothing that goes online starts; a run online ends:
//!                             install.network_off (retryable)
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

    /// One run for one account.
    fn run_once(
        &self,
        key: &AccountKey,
        app: &AppName,
        command: &Command,
        control: &dyn Control,
    ) -> Once {
        let online_needed = command.profile().online;
        let mut tally = Tally::default();
        let mut listing = false;
        let mut prerequisites: Vec<Prerequisite> = Vec::new();
        let mut said: Option<Said> = None;
        let mut done = false;
        if command.profile().online {
            control.progress(0, None);
        }
        let result = self.core.run(
            Some(key),
            command,
            &mut |text| {
                let line = output::read(text, listing);
                listing = match &line {
                    Line::PrerequisitesFollow => true,
                    Line::Prerequisite { name, command } => {
                        prerequisites.push(Prerequisite {
                            name: name.clone(),
                            command: command.clone(),
                        });
                        true
                    }
                    _ => false,
                };
                match line {
                    // The first failure that says what went wrong, else the first at all.
                    Line::Failure(f) => {
                        if matches!(said, None | Some(Said::Other)) {
                            said = Some(f);
                        }
                    }
                    Line::Done => done = true,
                    other => {
                        if tally.take(&other) {
                            let (bytes, total) = tally.bytes();
                            control.progress(bytes, total);
                        }
                    }
                }
            },
            &|| control.stop().is_some() || (online_needed && !(self.online)()),
        );
        match result {
            Err(RunFailed::Run(RunError::Stopped)) => {
                if online_needed && !(self.online)() {
                    Once::Failed(Failure::new(kinds::NETWORK_OFF, true))
                } else {
                    Once::Stopped
                }
            }
            Err(RunFailed::Tool(_)) => Once::Failed(Failure::new(kinds::FAILED, false)),
            Err(RunFailed::Run(_)) => Once::Failed(Failure::new(kinds::FAILED, true)),
            Ok(ran) if ran.code == 0 && (said.is_none() || done) => {
                if !prerequisites.is_empty() || matches!(command, Command::Uninstall { .. }) {
                    self.core.keep_prerequisites(app, &prerequisites);
                }
                Once::Finished
            }
            Ok(_) => match said.unwrap_or(Said::Other) {
                Said::NotOwned => Once::NotOwned,
                Said::NoSpace => Once::Failed(Failure::new(kinds::NO_SPACE, false)),
                Said::CannotWrite => Once::Failed(Failure::new(kinds::CANNOT_WRITE, false)),
                Said::SignedOut => Once::Failed(Failure::new(kinds::SIGNED_OUT, false)),
                Said::Unreachable => Once::Failed(Failure::new(kinds::UNREACHABLE, true)),
                Said::NotInstalled => Once::Failed(Failure::new(kinds::FAILED, false)),
                Said::Other => Once::Failed(Failure::new(kinds::FAILED, true)),
            },
        }
    }
}

enum Once {
    Finished,
    Stopped,
    /// This account does not own the game: the next one may.
    NotOwned,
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

    fn disk(&self, _target: &Target) -> String {
        self.base
            .as_ref()
            .map_or_else(|| "?".to_owned(), BasePath::disk)
    }

    fn run(&self, work: &Work, control: &dyn Control) -> Result<RunEnd, Failure> {
        let Some(app) = AppName::new(&work.target.external_id) else {
            return Err(Failure::new(kinds::FAILED, false));
        };
        let Some(command) = self.command(&app, work.verb) else {
            return Err(Failure::new(kinds::CANNOT_WRITE, false));
        };
        let accounts = self.accounts_for(&app, work.verb);
        if accounts.is_empty() {
            return Err(Failure::new(kinds::SIGNED_OUT, false));
        }
        for key in &accounts {
            if command.profile().online && !(self.online)() {
                return Err(Failure::new(kinds::NETWORK_OFF, true));
            }
            match self.run_once(key, &app, &command, control) {
                Once::Finished => return Ok(RunEnd::Finished),
                Once::Stopped => return Ok(RunEnd::Stopped),
                Once::Failed(failure) => return Err(failure),
                Once::NotOwned => {}
            }
        }
        Err(Failure::new(kinds::NOT_OWNED, false))
    }
}
