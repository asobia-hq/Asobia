//! The Epic provider in its own process: `asobia-plugin-epic` serves
//! [`EpicProvider`] over the plugin protocol (`docs/spec/plugins.md`) on
//! its standard input and output. The daemon starts it and answers its
//! host calls, within its manifest: Epic's data folder under `ProgramData`
//! to read, `stat` anywhere (install folders, the launcher's program),
//! nothing else (`docs/spec/provider-epic.md`). The program itself never
//! opens a file, reads the registry or starts anything.
//!
//! The library half holds what the program and its tests share: how the
//! provider is made from the handshake.

#![forbid(unsafe_code)]

use asobia_plugin::guest::StartRefused;
use asobia_plugin::protocol::InitializeParams;
use asobia_provider_epic::{EpicConfig, EpicProvider};

/// The program's file name, without the system's ending.
pub const PROGRAM: &str = "asobia-plugin-epic";

/// The provider for this handshake. Epic has no settings yet: the data
/// folder and the launcher are found through the host's known folders, the
/// only places the manifest lets the plugin read. Settings a newer daemon
/// may send are ignored.
pub fn provider(params: &InitializeParams) -> Result<EpicProvider, StartRefused> {
    let _ = params;
    Ok(EpicProvider::new(EpicConfig::default()))
}
