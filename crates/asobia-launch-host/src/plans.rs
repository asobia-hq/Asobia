//! The plan gate (`asobia_core::launch::PlanGate`) of the real computer:
//! the file system says whether a plan's program may run.
//!
//! - A `Spawn` program must lie inside the copy's install folder, as the
//!   system resolves both (`asobia_platform::same_place`), unless the
//!   caller trusts the provider to spawn anything (its own built-in games
//!   added by hand, whose program the user picked).
//! - A `ClientCommand` must be one of [`TrustedClient`]: a program the
//!   caller found itself (the same file, whatever the plan spells), with
//!   arguments that follow its rules, the copy's id checked as digits.

use std::path::{Path, PathBuf};

use asobia_api::{CopyRecord, HostPath};
use asobia_core::launch::PlanGate;
use asobia_platform::same_place;

/// One argument of a trusted client command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgRule {
    /// Exactly this text.
    Exact(String),
    /// This text followed by the copy's id, which must be digits only (no
    /// sign, no leading zero, at most 20): `steam://rungameid/` + `730`.
    ThenGameId(String),
}

/// A store client command the caller vouches for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedClient {
    /// The client's program, found by the caller (never taken from a plan).
    pub program: PathBuf,
    /// One rule per argument, in order; the plan must have exactly these.
    pub args: Vec<ArgRule>,
}

/// The real plan gate.
#[derive(Debug, Clone, Default)]
pub struct OsPlanGate {
    /// The provider is built in and trusted to start any program (games
    /// added by hand). For a plugin's plans: `false`.
    pub spawn_anywhere: bool,
    pub clients: Vec<TrustedClient>,
}

/// Digits only, no leading zero, not empty, at most 20 (a `u64`).
fn is_game_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 20
        && id.bytes().all(|b| b.is_ascii_digit())
        && !(id.len() > 1 && id.starts_with('0'))
}

impl TrustedClient {
    fn allows(&self, client: &Path, args: &[String], copy: &CopyRecord) -> bool {
        if args.len() != self.args.len() || !same_place::same_file(client, &self.program) {
            return false;
        }
        let id = copy.external_id.0.as_str();
        self.args.iter().zip(args).all(|(rule, arg)| match rule {
            ArgRule::Exact(text) => arg == text,
            ArgRule::ThenGameId(prefix) => {
                is_game_id(id) && arg.strip_prefix(prefix.as_str()) == Some(id)
            }
        })
    }
}

impl PlanGate for OsPlanGate {
    fn program_inside(&self, program: &HostPath, folder: &HostPath) -> bool {
        self.spawn_anywhere
            || same_place::is_inside(Path::new(program.as_str()), Path::new(folder.as_str()))
    }

    fn client_command(&self, client: &HostPath, args: &[String], copy: &CopyRecord) -> bool {
        let client = Path::new(client.as_str());
        self.clients.iter().any(|c| c.allows(client, args, copy))
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::{ExternalId, InstallState};

    use super::*;

    fn copy(id: &str) -> CopyRecord {
        CopyRecord {
            external_id: ExternalId(id.to_owned()),
            account: None,
            title: None,
            kind: asobia_api::AppKind::Game,
            install: InstallState::NotInstalled,
            save_roots: asobia_api::SaveRoots::default(),
            local_assets: Vec::new(),
            cloud: asobia_api::CloudInfo::default(),
            flags: asobia_api::CopyFlags::default(),
        }
    }

    fn text(path: &Path) -> HostPath {
        HostPath::new(path.to_str().unwrap_or_default())
    }

    #[test]
    fn only_the_trusted_client_with_the_copys_own_id_passes() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let steam = dir.path().join("steam.exe");
        let other = dir.path().join("cmd.exe");
        std::fs::write(&steam, b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&other, b"y").unwrap_or_else(|e| panic!("{e}"));
        let gate = OsPlanGate {
            spawn_anywhere: false,
            clients: vec![TrustedClient {
                program: steam.clone(),
                args: vec![
                    ArgRule::Exact("-silent".into()),
                    ArgRule::ThenGameId("steam://rungameid/".into()),
                ],
            }],
        };
        let args = |id: &str| vec!["-silent".to_owned(), format!("steam://rungameid/{id}")];
        assert!(gate.client_command(&text(&steam), &args("730"), &copy("730")));
        // Another program, another app, another argument, one more argument.
        assert!(!gate.client_command(&text(&other), &args("730"), &copy("730")));
        assert!(!gate.client_command(&text(&steam), &args("570"), &copy("730")));
        assert!(!gate.client_command(
            &text(&steam),
            &args("730 -shutdown"),
            &copy("730 -shutdown")
        ));
        assert!(!gate.client_command(&text(&steam), &args("0730"), &copy("0730")));
        let mut more = args("730");
        more.push("-console".into());
        assert!(!gate.client_command(&text(&steam), &more, &copy("730")));
        assert!(!gate.client_command(
            &text(&steam),
            &["-shutdown".to_owned(), "steam://rungameid/730".to_owned()],
            &copy("730")
        ));
    }

    #[test]
    fn a_spawned_program_must_be_inside_the_games_folder() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let game = dir.path().join("Game");
        std::fs::create_dir_all(&game).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(game.join("game.exe"), b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("tool.exe"), b"y").unwrap_or_else(|e| panic!("{e}"));
        let gate = OsPlanGate::default();
        assert!(gate.program_inside(&text(&game.join("game.exe")), &text(&game)));
        assert!(!gate.program_inside(&text(&dir.path().join("tool.exe")), &text(&game)));
        let trusting = OsPlanGate {
            spawn_anywhere: true,
            clients: Vec::new(),
        };
        assert!(trusting.program_inside(&text(&dir.path().join("tool.exe")), &text(&game)));
    }
}
