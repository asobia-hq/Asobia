//! Built-in provider for games the user adds by hand: a program on disk,
//! its arguments and its folder. Talks to the outside world only through
//! `HostApi`, and only to look at the user's own paths (`stat`).
//!
//! The user's list is its whole store: [`ManualProvider::new`] takes it,
//! [`LibraryProvider::scan`] reports each game as a copy, and
//! [`LibraryProvider::launch_plan`] starts the program ourselves and
//! follows its process tree. The contract is in `docs/spec/providers.md`.
//! The list itself comes from the data folder's games file, whose format is
//! [`games_file`].

#![forbid(unsafe_code)]

pub mod games_file;

use asobia_api::{
    AccountsReport, AppKind, AssetKind, Capability, CloudInfo, CopyFlags, CopyRecord, EntryKind,
    ExternalId, HostApi, HostError, HostPath, InstallState, Installation, Issue, IssueKind,
    LaunchExpectations, LaunchPlan, LaunchStep, LibraryProvider, LocalAsset, ProviderDescriptor,
    ProviderError, ProviderHealth, ProviderId, SaveRoots, ScanReport, ScanRequest, TrackingHint,
};

/// The provider's id.
pub const MANUAL_PROVIDER_ID: &str = "manual";

/// How long a game we start may take to show up again after a launcher
/// stub handed over (see `docs/spec/launch.md`).
const START_TIMEOUT_SECS: u32 = 60;

/// One game the user added by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualGame {
    /// The game's id in this provider.
    pub id: ExternalId,
    pub title: String,
    /// The program to start.
    pub exe: HostPath,
    pub args: Vec<String>,
    /// The working folder; `None` for the game's folder.
    pub cwd: Option<HostPath>,
    /// The game's own folder, where its programs live. `None` for the
    /// folder of `exe`. A launcher stub that hands over to a program
    /// outside our process tree is still followed by this folder.
    pub install_dir: Option<HostPath>,
    /// The program's icon, a picture the daemon keeps (absolute). Reported
    /// as the copy's icon when it is a plain file now.
    pub icon: Option<HostPath>,
}

impl ManualGame {
    /// The game's folder: the one given, or the folder of the program.
    pub fn folder(&self) -> Option<HostPath> {
        match &self.install_dir {
            Some(dir) => Some(dir.clone()),
            None => parent_dir(&self.exe),
        }
    }
}

/// The folder part of `path`, or `None` if it has none.
fn parent_dir(path: &HostPath) -> Option<HostPath> {
    let text = path.as_str().trim_end_matches(['/', '\\']);
    let cut = text.rfind(['/', '\\'])?;
    let parent = &text[..cut];
    // `C:\game.exe` and `/game` live in the root itself.
    match parent {
        "" => Some(HostPath::new(&text[..=cut])),
        p if p.len() == 2 && p.ends_with(':') => Some(HostPath::new(&text[..=cut])),
        p => Some(HostPath::new(p)),
    }
}

/// The provider of hand-added games.
#[derive(Debug, Clone, Default)]
pub struct ManualProvider {
    games: Vec<ManualGame>,
}

impl ManualProvider {
    pub fn new(games: Vec<ManualGame>) -> Self {
        Self { games }
    }

    fn game(&self, id: &ExternalId) -> Option<&ManualGame> {
        self.games.iter().find(|g| &g.id == id)
    }

    /// What `stat` says about `path`, if it is a path the host may open.
    fn kind_of(host: &dyn HostApi, path: &HostPath) -> Result<Option<EntryKind>, HostError> {
        if !path.is_local_absolute(host.os()) {
            return Err(HostError::InvalidPath);
        }
        match host.stat(path) {
            Ok(stat) => Ok(Some(stat.kind)),
            Err(HostError::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// One game as a copy, and what went wrong looking at it.
    fn copy_of(host: &dyn HostApi, game: &ManualGame, issues: &mut Vec<Issue>) -> CopyRecord {
        let issue = |kind, cause| Issue {
            kind,
            subject: Some(format!("game {}", game.id)),
            cause,
            external_id: Some(game.id.clone()),
        };
        let folder = game.folder();
        let install = match (Self::kind_of(host, &game.exe), &folder) {
            (Ok(Some(EntryKind::File)), Some(dir)) => InstallState::Installed(installation(dir)),
            (Ok(_), Some(dir)) => match Self::kind_of(host, dir) {
                Ok(Some(EntryKind::Dir)) => {
                    issues.push(issue(IssueKind::Missing, None));
                    InstallState::Incomplete(installation(dir))
                }
                _ => {
                    issues.push(issue(IssueKind::Missing, None));
                    InstallState::Unavailable
                }
            },
            (Err(HostError::InvalidPath), _) | (_, None) => {
                issues.push(issue(IssueKind::RefusedPath, None));
                InstallState::Unavailable
            }
            (Err(cause), _) => {
                issues.push(issue(IssueKind::Unreadable, Some(cause)));
                InstallState::Unavailable
            }
        };
        let base = install.installation().map(|i| i.dir.clone());
        let local_assets = game
            .icon
            .iter()
            .filter(|icon| matches!(Self::kind_of(host, icon), Ok(Some(EntryKind::File))))
            .map(|icon| LocalAsset {
                kind: AssetKind::Icon,
                language: None,
                high_res: false,
                path: icon.clone(),
            })
            .collect();
        CopyRecord {
            external_id: game.id.clone(),
            account: None,
            title: Some(game.title.clone()),
            kind: AppKind::Game,
            install,
            save_roots: SaveRoots {
                root: None,
                base,
                store_game_id: None,
            },
            local_assets,
            remote_assets: Vec::new(),
            store_page: None,
            store_art: None,
            cloud: CloudInfo::default(),
            flags: CopyFlags::default(),
        }
    }
}

fn installation(dir: &HostPath) -> Installation {
    Installation {
        library: dir.clone(),
        dir: dir.clone(),
        size_bytes: None,
        build: None,
    }
}

impl LibraryProvider for ManualProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId(MANUAL_PROVIDER_ID.to_owned()),
            capabilities: vec![Capability::Launch],
            permissions: Vec::new(),
        }
    }

    /// Always there: the list is the user's own.
    fn health(&self, _host: &dyn HostApi) -> ProviderHealth {
        ProviderHealth::ok()
    }

    /// Hand-added games belong to no store account.
    fn accounts(&self, _host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        Ok(AccountsReport {
            accounts: Vec::new(),
            health: ProviderHealth::ok(),
        })
    }

    /// Each game as a copy: installed if its program is there, incomplete
    /// if only its folder is, unavailable otherwise (a drive that is not
    /// plugged in). Sorted by id.
    fn scan(
        &self,
        host: &dyn HostApi,
        _request: &ScanRequest,
    ) -> Result<ScanReport, ProviderError> {
        let mut issues = Vec::new();
        let mut copies: Vec<CopyRecord> = self
            .games
            .iter()
            .map(|game| Self::copy_of(host, game, &mut issues))
            .collect();
        copies.sort_by(|a, b| a.external_id.cmp(&b.external_id));
        Ok(ScanReport {
            copies,
            accounts: Vec::new(),
            store_user_ids: Vec::new(),
            accounts_left_out: Vec::new(),
            health: ProviderHealth::from_issues(issues),
            incomplete: false,
            not_installed_incomplete: false,
            not_installed_kept: Vec::new(),
        })
    }

    /// Start the program ourselves and follow its process tree. Built from
    /// the provider's own list, not from the copy's fields: the copy only
    /// names the game.
    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        let game = self
            .game(&copy.external_id)
            .ok_or(ProviderError::NotLaunchable)?;
        match Self::kind_of(host, &game.exe) {
            Ok(Some(EntryKind::File)) => {}
            Ok(_) | Err(HostError::InvalidPath) => return Err(ProviderError::NotLaunchable),
            Err(cause) => return Err(ProviderError::Host { cause }),
        }
        let cwd = match (&game.cwd, game.folder()) {
            (Some(cwd), _) => Some(cwd.clone()),
            (None, folder) => folder,
        };
        // The folder too must be one the host may look at (a local drive, no
        // link on the way): the game would start in it.
        if let Some(cwd) = &cwd {
            match Self::kind_of(host, cwd) {
                Ok(Some(EntryKind::Dir)) => {}
                Ok(_) | Err(HostError::InvalidPath) => return Err(ProviderError::NotLaunchable),
                Err(cause) => return Err(ProviderError::Host { cause }),
            }
        }
        Ok(LaunchPlan {
            steps: vec![LaunchStep::Spawn {
                exe: game.exe.clone(),
                args: game.args.clone(),
                cwd,
            }],
            tracking: TrackingHint::ProcessTree,
            expect: LaunchExpectations {
                start_timeout_secs: START_TIMEOUT_SECS,
                client_may_prompt: false,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::fake_host::FakeHost;
    use asobia_api::loopback::LoopbackProvider;
    use asobia_api::{HealthState, HostOs};

    use super::*;

    fn game(id: &str, exe: &str) -> ManualGame {
        ManualGame {
            id: ExternalId(id.to_owned()),
            title: format!("Game {id}"),
            exe: HostPath::new(exe),
            args: vec!["-windowed".to_owned()],
            cwd: None,
            install_dir: None,
            icon: None,
        }
    }

    fn host() -> FakeHost {
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(r"C:\Games\One\one.exe", b"MZ".to_vec());
        host.add_dir(r"C:\Games\Two");
        host
    }

    fn provider() -> ManualProvider {
        ManualProvider::new(vec![
            game("two", r"C:\Games\Two\two.exe"),
            game("one", r"C:\Games\One\one.exe"),
            game("gone", r"E:\Unplugged\gone.exe"),
            game("share", r"\\server\share\game.exe"),
        ])
    }

    #[test]
    fn the_folder_of_a_program() {
        let folder = |exe: &str| parent_dir(&HostPath::new(exe)).map(HostPath::into_string);
        assert_eq!(
            folder(r"C:\Games\One\one.exe").as_deref(),
            Some(r"C:\Games\One")
        );
        assert_eq!(folder(r"C:\one.exe").as_deref(), Some(r"C:\"));
        assert_eq!(folder("/srv/games/one").as_deref(), Some("/srv/games"));
        assert_eq!(folder("/one").as_deref(), Some("/"));
        assert_eq!(folder("one.exe"), None);
    }

    #[test]
    fn scan_says_which_games_are_there() {
        let report = provider().scan(&host(), &ScanRequest::default()).unwrap();
        let ids: Vec<&str> = report
            .copies
            .iter()
            .map(|c| c.external_id.0.as_str())
            .collect();
        assert_eq!(ids, ["gone", "one", "share", "two"]);
        let state = |id: &str| {
            let copy = report
                .copies
                .iter()
                .find(|c| c.external_id.0 == id)
                .unwrap();
            (copy.install.clone(), copy.save_roots.base.clone())
        };
        let (one, base) = state("one");
        assert!(matches!(one, InstallState::Installed(_)));
        assert_eq!(
            base.map(HostPath::into_string).as_deref(),
            Some(r"C:\Games\One")
        );
        assert!(matches!(state("two").0, InstallState::Incomplete(_)));
        assert_eq!(state("gone"), (InstallState::Unavailable, None));
        assert_eq!(state("share"), (InstallState::Unavailable, None));
        assert_eq!(report.health.state, HealthState::Degraded);
        let kinds: Vec<IssueKind> = report.health.issues.iter().map(|i| i.kind).collect();
        assert!(kinds.contains(&IssueKind::RefusedPath));
        assert!(kinds.contains(&IssueKind::Missing));
    }

    #[test]
    fn an_icon_that_is_there_is_the_copys_icon() {
        let mut host = host();
        host.add_file(r"C:\Data\icons\one.png", b"png".to_vec());
        let mut one = game("one", r"C:\Games\One\one.exe");
        one.icon = Some(HostPath::new(r"C:\Data\icons\one.png"));
        let mut two = game("two", r"C:\Games\Two\two.exe");
        two.icon = Some(HostPath::new(r"C:\Data\icons\gone.png"));
        let report = ManualProvider::new(vec![one, two])
            .scan(&host, &ScanRequest::default())
            .unwrap();
        let icons: Vec<Vec<&str>> = report
            .copies
            .iter()
            .map(|c| c.local_assets.iter().map(|a| a.path.as_str()).collect())
            .collect();
        assert_eq!(icons, [vec![r"C:\Data\icons\one.png"], vec![]]);
        assert_eq!(report.copies[0].local_assets[0].kind, AssetKind::Icon);
    }

    #[test]
    fn the_plan_starts_the_program_and_follows_its_tree() {
        let host = host();
        let provider = provider();
        let report = provider.scan(&host, &ScanRequest::default()).unwrap();
        let one = report
            .copies
            .iter()
            .find(|c| c.external_id.0 == "one")
            .unwrap();
        let plan = provider.launch_plan(&host, one).unwrap();
        assert_eq!(
            plan.steps,
            [LaunchStep::Spawn {
                exe: HostPath::new(r"C:\Games\One\one.exe"),
                args: vec!["-windowed".to_owned()],
                cwd: Some(HostPath::new(r"C:\Games\One")),
            }]
        );
        assert_eq!(plan.tracking, TrackingHint::ProcessTree);
        // The same through JSON, as a plugin would answer.
        let looped = LoopbackProvider::new(provider.clone());
        assert_eq!(looped.launch_plan(&host, one), Ok(plan));
        assert_eq!(looped.scan(&host, &ScanRequest::default()), Ok(report));
    }

    /// Red team: the working folder was checked by its spelling only, so a
    /// game could start in a mapped network drive or behind a link.
    #[test]
    fn a_working_folder_the_host_refuses_is_not_launched_in() {
        let mut host = host();
        host.add_dir(r"C:\Saves");
        host.add_link(r"C:\Share", r"\\server\share");
        host.add_file(r"C:\notes.txt", b"x".to_vec());
        let plan_with = |cwd: &str| {
            let mut one = game("one", r"C:\Games\One\one.exe");
            one.cwd = Some(HostPath::new(cwd));
            let provider = ManualProvider::new(vec![one]);
            let report = provider.scan(&host, &ScanRequest::default()).unwrap();
            provider.launch_plan(&host, &report.copies[0])
        };
        assert!(plan_with(r"C:\Saves").is_ok());
        for cwd in [
            r"\\server\share",
            r"C:\Share",
            r"C:\Share\saves",
            r"C:\Missing",
            r"C:\notes.txt",
        ] {
            assert_eq!(plan_with(cwd), Err(ProviderError::NotLaunchable), "{cwd}");
        }
    }

    #[test]
    fn games_without_their_program_or_unknown_ones_cannot_be_launched() {
        let host = host();
        let provider = provider();
        let report = provider.scan(&host, &ScanRequest::default()).unwrap();
        for id in ["two", "gone", "share"] {
            let copy = report
                .copies
                .iter()
                .find(|c| c.external_id.0 == id)
                .unwrap();
            assert_eq!(
                provider.launch_plan(&host, copy),
                Err(ProviderError::NotLaunchable),
                "{id}"
            );
        }
        let mut stranger = report.copies[0].clone();
        stranger.external_id = ExternalId("stranger".to_owned());
        assert_eq!(
            provider.launch_plan(&host, &stranger),
            Err(ProviderError::NotLaunchable)
        );
    }
}
