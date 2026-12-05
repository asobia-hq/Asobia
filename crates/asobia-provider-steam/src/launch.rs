//! The launch plan for a Steam game: ask the Steam client to start it,
//! and follow the game by its install folder.
//!
//! This is what Playnite does (`steam.exe -silent steam://rungameid/<id>`
//! and a watch on the processes in the install folder). Steam starts the
//! game itself (it is the DRM host), so the game is never in a process
//! tree we started, and `steam.exe` may already run or keep running for
//! hours: only the install folder tells.
//!
//! The provider starts nothing. It checks what it hands over: the app id
//! must be a strict Steam id (it ends up on Steam's command line), the
//! copy must be fully installed, and the client program must be there.

use asobia_api::{
    CopyRecord, EntryKind, HostApi, HostOs, HostPath, InstallState, LaunchExpectations, LaunchPlan,
    LaunchStep, ProviderError, TrackingHint,
};

use crate::numbers::parse_id;

/// How long Steam may take before the game shows up: it may update the
/// game, sync the cloud or ask which launch option to use first.
const START_TIMEOUT_SECS: u32 = 300;

/// The Steam client program inside the Steam folder, per system. macOS
/// keeps it inside an app bundle; not supported yet.
fn client_program(os: HostOs) -> Option<&'static str> {
    match os {
        HostOs::Windows => Some("steam.exe"),
        HostOs::Linux => Some("steam.sh"),
        HostOs::MacOs => None,
    }
}

/// The Steam client program in the Steam folder `steam`, if it is a file.
pub(crate) fn client_path(host: &dyn HostApi, steam: &HostPath) -> Result<HostPath, ProviderError> {
    let program = client_program(host.os()).ok_or(ProviderError::Unsupported)?;
    let client = steam.join(program);
    match host.stat(&client) {
        Ok(stat) if stat.kind == EntryKind::File => Ok(client),
        // Steam's folder is there but its program is not: a broken or
        // half-removed install, the same as no Steam for a launch.
        Ok(_) | Err(asobia_api::HostError::NotFound) => Err(ProviderError::StoreNotFound),
        Err(cause) => Err(ProviderError::Host { cause }),
    }
}

/// The plan for `copy`, with `steam` the Steam folder this provider found.
pub(crate) fn launch_plan(
    host: &dyn HostApi,
    steam: &HostPath,
    copy: &CopyRecord,
) -> Result<LaunchPlan, ProviderError> {
    let app = parse_id(&copy.external_id.0).ok_or(ProviderError::NotLaunchable)?;
    let InstallState::Installed(installation) = &copy.install else {
        // Downloading, updating, broken or not there: Steam would start
        // an update or an install, not the game.
        return Err(ProviderError::NotLaunchable);
    };
    let os = host.os();
    if !installation.dir.is_local_absolute(os) {
        return Err(ProviderError::NotLaunchable);
    }
    let client = client_path(host, steam)?;
    Ok(LaunchPlan {
        steps: vec![LaunchStep::ClientCommand {
            client,
            args: vec!["-silent".to_owned(), format!("steam://rungameid/{app}")],
        }],
        tracking: TrackingHint::InstallDir {
            dirs: vec![installation.dir.clone()],
            exclude: Vec::new(),
        },
        expect: LaunchExpectations {
            start_timeout_secs: START_TIMEOUT_SECS,
            client_may_prompt: true,
        },
    })
}
