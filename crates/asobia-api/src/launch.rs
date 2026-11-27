//! `LaunchPlan`: how a provider says "this is how the game starts, and
//! this is how you can tell it runs".
//!
//! The provider describes, the core acts (architecture plan, section 8.2).
//! A provider never starts anything itself: it answers
//! [`LibraryProvider::launch_plan`](crate::provider::LibraryProvider::launch_plan)
//! with plain data, and the launch pipeline in `asobia-core` runs it. The
//! rules of the pipeline are in `docs/spec/launch.md`.
//!
//! v0.1 has two steps ([`LaunchStep::Spawn`], [`LaunchStep::ClientCommand`])
//! and two ways to follow a game ([`TrackingHint::ProcessTree`],
//! [`TrackingHint::InstallDir`]). More are planned (opening a URI,
//! activating a Store app, a brokered tool such as `legendary`); both enums
//! are `#[non_exhaustive]` and read an unknown kind from a newer plugin as
//! `Unknown`, which the core refuses with a clear error instead of
//! guessing.

use serde::{Deserialize, Serialize};

use crate::path::HostPath;

/// What the core should do to start a game, and how to follow it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchPlan {
    /// What to run, in order. v0.1 runs exactly one step.
    pub steps: Vec<LaunchStep>,
    /// How to tell that the game runs and when it has exited.
    pub tracking: TrackingHint,
    pub expect: LaunchExpectations,
}

/// One thing to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum LaunchStep {
    /// Start a program ourselves. The core follows the whole tree of
    /// processes it starts.
    Spawn {
        exe: HostPath,
        args: Vec<String>,
        /// The working folder, or `None` for the folder of `exe`.
        cwd: Option<HostPath>,
    },
    /// Ask the store client to start the game
    /// (`steam.exe -silent steam://rungameid/<id>`). The client may already
    /// run and hand the request to itself, or keep running for hours after
    /// the game, so its own processes never count as the game.
    ClientCommand {
        /// The store client's program.
        client: HostPath,
        args: Vec<String>,
    },
    /// A step kind this build does not know (written by a newer plugin).
    /// Never written; the core refuses to run it.
    #[serde(other)]
    Unknown,
}

/// How the core tells that the game runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum TrackingHint {
    /// The game is the tree of processes the core started (on Windows, a
    /// Job Object). If the first process is a launcher stub that exits
    /// within seconds and hands over to a program outside the tree, the
    /// core switches to the copy's install folder on its own.
    ProcessTree,
    /// The game is any process whose program lies inside one of `dirs`
    /// (the store client starts it, not us). Programs named in `exclude`
    /// (exe file names, such as a crash reporter in the game folder) never
    /// count. The core adds its own list of names that never count.
    InstallDir {
        dirs: Vec<HostPath>,
        exclude: Vec<String>,
    },
    /// A tracking kind this build does not know. Never written; the core
    /// refuses to run a plan with it.
    #[serde(other)]
    Unknown,
}

/// What the core may expect while the game starts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchExpectations {
    /// How long the game may take to show up after the step ran, in
    /// seconds. A store client may update the game or show a dialog first.
    pub start_timeout_secs: u32,
    /// The store client may show a window of its own before the game
    /// starts (a login, an update, "choose a launch option"). Only shown to
    /// the user as a hint while waiting.
    pub client_may_prompt: bool,
}

/// Where to go on reading what the store client says about a launch: a
/// position the provider gave back with its last [`ClientNews`]. Opaque to
/// the core (Steam: a byte offset in its console log).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ClientCursor(pub u64);

/// What the store client said about the launch of one copy since a
/// [`ClientCursor`] ([`LibraryProvider::launch_news`](crate::provider::LibraryProvider::launch_news)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientNews {
    /// Where to read on next time.
    pub cursor: ClientCursor,
    /// The client's last word about this copy since the cursor, if any.
    pub said: Option<ClientSays>,
}

/// What a store client says about a launch it was asked for. Only a hint:
/// the processes stay the proof that the game runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientSays {
    /// It works on the launch (an update, the cloud, a licence check).
    Working,
    /// It waits for the user in a window of its own (a launch option, an
    /// agreement, a cloud conflict).
    Asking,
    /// It started the game's process.
    Started,
    /// It will not start the game.
    Refused { reason: ClientRefusal },
    /// A word this build does not know (from a newer plugin).
    #[serde(other)]
    Unknown,
}

/// Why a store client will not start a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ClientRefusal {
    /// The account signed in to the client does not own the game.
    NotOwned,
    /// The client says the game is not installed.
    NotInstalled,
    /// Any other reason, or one this build does not know.
    #[serde(other)]
    Other,
}

impl LaunchPlan {
    /// The one step of a v0.1 plan, if the plan has exactly one.
    pub fn single_step(&self) -> Option<&LaunchStep> {
        match self.steps.as_slice() {
            [step] => Some(step),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kinds_from_a_newer_plugin_read_as_unknown() {
        let step: LaunchStep = serde_json::from_str(r#"{"kind":"open_uri","uri":"x"}"#).unwrap();
        assert_eq!(step, LaunchStep::Unknown);
        let tracking: TrackingHint =
            serde_json::from_str(r#"{"kind":"process_names","names":["a.exe"]}"#).unwrap();
        assert_eq!(tracking, TrackingHint::Unknown);
    }

    #[test]
    fn a_plan_survives_json() {
        let plan = LaunchPlan {
            steps: vec![LaunchStep::ClientCommand {
                client: HostPath::new(r"C:\Steam\steam.exe"),
                args: vec!["-silent".into(), "steam://rungameid/10".into()],
            }],
            tracking: TrackingHint::InstallDir {
                dirs: vec![HostPath::new(r"C:\Steam\steamapps\common\Game")],
                exclude: vec!["crash.exe".into()],
            },
            expect: LaunchExpectations {
                start_timeout_secs: 300,
                client_may_prompt: true,
            },
        };
        let text = serde_json::to_string(&plan).unwrap();
        let back: LaunchPlan = serde_json::from_str(&text).unwrap();
        assert_eq!(back, plan);
    }

    #[test]
    fn client_news_survive_json_and_unknown_words_read_as_unknown() {
        let news = ClientNews {
            cursor: ClientCursor(42),
            said: Some(ClientSays::Refused {
                reason: ClientRefusal::NotOwned,
            }),
        };
        let text = serde_json::to_string(&news).unwrap();
        assert_eq!(serde_json::from_str::<ClientNews>(&text).unwrap(), news);
        let said: ClientSays = serde_json::from_str(r#"{"kind":"downloading"}"#).unwrap();
        assert_eq!(said, ClientSays::Unknown);
        let said: ClientSays =
            serde_json::from_str(r#"{"kind":"refused","reason":"region"}"#).unwrap();
        assert_eq!(
            said,
            ClientSays::Refused {
                reason: ClientRefusal::Other
            }
        );
    }
}
