//! The Steam provider in its own process: `asobia-plugin-steam` serves
//! [`SteamProvider`] over the plugin protocol (`docs/spec/plugins.md`) on
//! its standard input and output. The daemon starts it and answers its
//! host calls; the program itself never opens a file, reads the registry
//! or starts anything.
//!
//! The library half holds what the program and its tests share: how the
//! provider is made from the handshake's settings.

#![forbid(unsafe_code)]

use asobia_api::HostPath;
use asobia_plugin::guest::StartRefused;
use asobia_plugin::protocol::InitializeParams;
use asobia_provider_steam::{SteamConfig, SteamProvider};

/// The program's file name, without the system's ending.
pub const PROGRAM: &str = "asobia-plugin-steam";

/// The setting with the Steam folder the user chose, if any.
pub const STEAM_DIR_SETTING: &str = "steam_dir";

/// The provider for this handshake. A `steam_dir` that is not text is
/// refused (the start fails with `plugin.refused`): guessing another folder
/// would scan something the user did not choose.
pub fn provider(params: &InitializeParams) -> Result<SteamProvider, StartRefused> {
    let steam_dir = match params.settings.get(STEAM_DIR_SETTING) {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(dir)) => Some(HostPath::new(dir.clone())),
        Some(_) => return Err(StartRefused),
    };
    Ok(SteamProvider::new(SteamConfig { steam_dir }))
}
