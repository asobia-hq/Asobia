//! The plan gate (`asobia_core::launch::PlanGate`) of the real computer:
//! what a provider's plan may run, decided by the caller, and **built** by
//! the caller.
//!
//! - A `ClientCommand` is admitted only when it names the very file of a
//!   [`TrustedClient`] (found by the caller, compared by the file system,
//!   `asobia_platform::same_place`) with arguments that follow its rules.
//!   The step that runs is then built here from the caller's own program
//!   path and the rules, with the copy's id checked as digits: nothing of
//!   the plan's own text reaches the command line but that id.
//! - A `Spawn` runs only for a provider the caller trusts to start its own
//!   programs ([`SpawnRule::Anywhere`]: the games the user added by hand).
//!   For a plugin it is refused: binding a spawn to a checked file (and
//!   Windows' own name lookup, `game` against `game.exe`) is stage 2
//!   (`docs/spec/plugins.md`).

use std::path::{Path, PathBuf};

use asobia_api::{CopyRecord, HostPath, LaunchStep};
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

/// Whether a provider's `Spawn` steps run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SpawnRule {
    /// Never (a plugin's plans).
    #[default]
    Never,
    /// As the plan says: a built-in provider whose programs the user chose.
    Anywhere,
}

/// The real plan gate.
#[derive(Debug, Clone, Default)]
pub struct OsPlanGate {
    pub spawn: SpawnRule,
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
    /// The arguments as the rules build them for `copy`, if its id is one.
    fn build_args(&self, copy: &CopyRecord) -> Option<Vec<String>> {
        let id = copy.external_id.0.as_str();
        self.args
            .iter()
            .map(|rule| match rule {
                ArgRule::Exact(text) => Some(text.clone()),
                ArgRule::ThenGameId(prefix) => is_game_id(id).then(|| format!("{prefix}{id}")),
            })
            .collect()
    }

    /// The step to run instead of the plan's, when the plan's is this
    /// client's command for `copy`.
    fn admit(&self, client: &Path, args: &[String], copy: &CopyRecord) -> Option<LaunchStep> {
        let built = self.build_args(copy)?;
        if built != args || !same_place::same_file(client, &self.program) {
            return None;
        }
        Some(LaunchStep::ClientCommand {
            client: HostPath::new(self.program.to_str()?),
            args: built,
        })
    }
}

impl PlanGate for OsPlanGate {
    fn admit(&self, step: &LaunchStep, copy: &CopyRecord) -> Result<LaunchStep, &'static str> {
        match step {
            LaunchStep::Spawn { .. } => match self.spawn {
                SpawnRule::Anywhere => Ok(step.clone()),
                SpawnRule::Never => Err("exe"),
            },
            LaunchStep::ClientCommand { client, args } => {
                let client = Path::new(client.as_str());
                self.clients
                    .iter()
                    .find_map(|c| c.admit(client, args, copy))
                    .ok_or("client")
            }
            _ => Err("exe"),
        }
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

    fn command(client: &Path, args: Vec<String>) -> LaunchStep {
        LaunchStep::ClientCommand {
            client: text(client),
            args,
        }
    }

    #[test]
    fn only_the_trusted_client_with_the_copys_own_id_runs_and_as_built_here() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let steam = dir.path().join("steam.exe");
        let other = dir.path().join("cmd.exe");
        std::fs::write(&steam, b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(&other, b"y").unwrap_or_else(|e| panic!("{e}"));
        let gate = OsPlanGate {
            spawn: SpawnRule::Never,
            clients: vec![TrustedClient {
                program: steam.clone(),
                args: vec![
                    ArgRule::Exact("-silent".into()),
                    ArgRule::ThenGameId("steam://rungameid/".into()),
                ],
            }],
        };
        let args = |id: &str| vec!["-silent".to_owned(), format!("steam://rungameid/{id}")];
        // Spelled otherwise (a `.` part), the same file: the step that runs
        // carries the gate's own path.
        let spelled = dir.path().join(".").join("steam.exe");
        assert_eq!(
            gate.admit(&command(&spelled, args("730")), &copy("730")),
            Ok(command(&steam, args("730")))
        );
        for (client, args, id) in [
            (&other, args("730"), "730"),
            (&steam, args("570"), "730"),
            (&steam, args("730 -shutdown"), "730 -shutdown"),
            (&steam, args("0730"), "0730"),
            (
                &steam,
                vec!["-shutdown".to_owned(), "steam://rungameid/730".to_owned()],
                "730",
            ),
        ] {
            assert_eq!(
                gate.admit(&command(client, args.clone()), &copy(id)),
                Err("client"),
                "{args:?}"
            );
        }
        let mut more = args("730");
        more.push("-console".into());
        assert_eq!(
            gate.admit(&command(&steam, more), &copy("730")),
            Err("client")
        );
    }

    #[test]
    fn a_spawn_runs_only_for_a_provider_trusted_with_it() {
        let spawn = LaunchStep::Spawn {
            exe: HostPath::new(r"C:\Games\Game\game.exe"),
            args: Vec::new(),
            cwd: None,
        };
        assert_eq!(OsPlanGate::default().admit(&spawn, &copy("1")), Err("exe"));
        let trusting = OsPlanGate {
            spawn: SpawnRule::Anywhere,
            clients: Vec::new(),
        };
        assert_eq!(trusting.admit(&spawn, &copy("1")), Ok(spawn.clone()));
    }
}
