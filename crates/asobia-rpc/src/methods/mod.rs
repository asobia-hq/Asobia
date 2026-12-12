//! Protocol v1: the methods and events of Asobia v0.1.
//!
//! These are wire types. They describe what travels between the daemon and
//! its clients and nothing else; the engine's own types live in their
//! crates and are converted at the daemon's edge. The full table, with the
//! errors of each method, is in `docs/spec/ipc.md`, "Methods".
//!
//! Compatibility rules (within one major version):
//! - only additions: new methods, new events, new optional fields;
//! - both sides ignore fields they do not know (no `deny_unknown_fields`);
//! - an enum value a client does not know reads as `unknown`, so a newer
//!   daemon never breaks an older window.
//!
//! | Method | Params | Result |
//! |---|---|---|
//! | `core.hello` | [`handshake::HelloParams`] | [`handshake::HelloResult`] |
//! | `library.list` | [`library::LibraryListParams`] | [`library::LibraryListResult`] (paged) |
//! | `game.get` | [`GameRef`] | [`library::GameDetails`] (1.3: `hero`, `logo`) |
//! | `game.set_hidden` (1.6) | [`library::SetHiddenParams`] | [`NoResult`](crate::method::NoResult) |
//! | `game.remove` (1.6) | [`GameRef`] | [`NoResult`](crate::method::NoResult) |
//! | `game.set_no_saves` (1.6) | [`library::SetNoSavesParams`] | [`NoResult`](crate::method::NoResult) |
//! | `game.install` (1.1; 1.16: a job of Asobia's queue) | [`GameRef`] | [`installs::InstallStarted`] |
//! | `game.update` (1.16) | [`GameRef`] | [`installs::InstallStarted`] |
//! | `game.repair` (1.16) | [`GameRef`] | [`installs::InstallStarted`] |
//! | `game.uninstall` (1.16) | [`installs::UninstallParams`] | [`installs::InstallStarted`] |
//! | `installs.list` (1.16) | [`NoParams`](crate::method::NoParams) | [`installs::InstallsListResult`] |
//! | `installs.pause` (1.16) | [`jobs::JobRef`] | [`NoResult`](crate::method::NoResult) |
//! | `installs.resume` (1.16) | [`jobs::JobRef`] | [`NoResult`](crate::method::NoResult) |
//! | `installs.cancel` (1.16) | [`jobs::JobRef`] | [`NoResult`](crate::method::NoResult) |
//! | `installs.plan` (draft, feature `install_plan`) | [`install_plan::PlanParams`] | [`install_plan::InstallPlan`] |
//! | `installs.start` (draft, feature `install_plan`) | [`install_plan::StartParams`] | [`installs::InstallStarted`] |
//! | `game.trailer` (1.1; 1.9: `movie`, `lang`; 1.10: `quality`; 1.12: `from_ms`, `release`) | [`library::GameTrailerParams`] | [`library::GameTrailerResult`] |
//! | `game.launch` (1.4) | [`launch::GameLaunchParams`] | [`jobs::JobTicket`] |
//! | `saves.list` | [`GameRef`] | [`saves::SavesListResult`] |
//! | `saves.snapshot` | [`saves::SnapshotParams`] | [`jobs::JobTicket`] |
//! | `saves.restore.plan` | [`saves::RestoreTarget`] | [`saves::RestorePlan`] |
//! | `saves.restore` | [`saves::RestoreParams`] | [`jobs::JobTicket`] |
//! | `saves.undo` | [`GameRef`] | [`jobs::JobTicket`] |
//! | `jobs.cancel` | [`jobs::JobRef`] | [`NoResult`](crate::method::NoResult) |
//! | `settings.get` (1.2) | [`settings::SettingsGetParams`] | [`settings::SettingsGetResult`] |
//! | `settings.set` (1.2) | [`settings::SettingsSetParams`] | [`settings::SettingsSetResult`] |
//! | `trailers.cache.get` (1.2) | [`NoParams`](crate::method::NoParams) | [`media::TrailerCache`] |
//! | `trailers.cache.clear` (1.2) | [`NoParams`](crate::method::NoParams) | [`media::TrailerCacheCleared`] |
//! | `library.inspect` (1.5) | [`add::InspectParams`] | [`add::InspectResult`] |
//! | `library.add` (1.5) | [`add::AddParams`] | [`add::AddResult`] |
//! | `library.identify` (1.6) | [`add::InspectParams`] | [`add::IdentifyResult`] |
//! | `saves.locations` (1.6) | [`GameRef`] | [`saves::SaveLocations`] |
//! | `saves.overview` (1.6) | [`NoParams`](crate::method::NoParams) | [`saves::SavesOverviewResult`] |
//! | `game.sessions` (1.7) | [`tabs::GameSessionsParams`] | [`tabs::GameSessionsResult`] |
//! | `game.about` (1.7) | [`tabs::GameAboutParams`] | [`tabs::GameAboutResult`] |
//! | `game.open_folder` (1.7) | [`GameRef`] | [`NoResult`](crate::method::NoResult) |
//! | `game.media` (1.8; 1.9: `retry`) | [`tabs::GameMediaParams`] | [`tabs::GameMediaResult`] |
//! | `epic.accounts` (1.17) | [`NoParams`](crate::method::NoParams) | [`epic::EpicState`] |
//! | `epic.sign_in` (1.17; 1.18: `way`) | [`epic::EpicSignInParams`] | [`NoResult`](crate::method::NoResult) |
//! | `epic.sign_in_code` (1.18) | [`epic::EpicSignInCodeParams`] | [`NoResult`](crate::method::NoResult) |
//! | `epic.sign_in_cancel` (1.17) | [`NoParams`](crate::method::NoParams) | [`NoResult`](crate::method::NoResult) |
//! | `epic.sign_out` (1.17) | [`epic::EpicAccountRef`] | [`NoResult`](crate::method::NoResult) |
//! | `saves.pin` (1.6) | [`saves::PinParams`] | [`NoResult`](crate::method::NoResult) |
//!
//! | Event | Payload |
//! |---|---|
//! | `job.progress` | [`events::JobProgress`] |
//! | `game.state` | [`events::GameStateChanged`] |
//! | `library.changed` (1.11) | [`events::LibraryChanged`] |
//! | `install.changed` (1.16) | [`installs::InstallJob`] |
//! | `epic.changed` (1.17) | [`epic::EpicState`] |

use serde::{Deserialize, Serialize};

pub mod add;
pub mod epic;
pub mod events;
pub mod handshake;
pub mod install_plan;
pub mod installs;
pub mod jobs;
pub mod launch;
pub mod library;
pub mod media;
pub mod saves;
pub mod settings;
pub mod tabs;

/// The protocol version this crate speaks. See `core.hello`.
pub const PROTOCOL_VERSION: handshake::ProtocolVersion = handshake::ProtocolVersion {
    major: 1,
    minor: 18,
};

/// A game of the library: the vault's game key, such as `steam-1245620`
/// or `local-<uuid>`. Stable across devices.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GameId(pub String);

/// A snapshot: the UUID of its manifest.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SnapshotId(pub String);

/// Params of the methods that name only a game.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameRef {
    pub game: GameId,
}
