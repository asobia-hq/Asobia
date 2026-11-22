//! `game.install`: opens the store's own download of a game that is not
//! installed. For Steam, `steam://install/<appid>` through the system's
//! handler of `steam:` links (`asobia_platform::opener`): Steam starts if it
//! does not run and shows its install dialog. Asobia writes nothing.
//!
//! The window calls it only when the user presses Download, because it
//! starts Steam. Tests hand the daemon a fake opener.

use asobia_platform::opener::{Opener, StoreLink};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;

use crate::library::Library;
use crate::log::Log;

/// Opens the download of `game`. `library.unknown_game` for a game the
/// library does not show; `library.not_installable` for one without a
/// Steam copy, already installed, or with an app id that is not strict;
/// `library.store_unavailable` when the link could not be opened.
pub fn install(
    library: &Library,
    opener: &dyn Opener,
    log: &Log,
    game: &GameId,
) -> Result<(), RpcError> {
    let app = match library.steam_app(game) {
        Ok(Some(app)) => app,
        Ok(None) => return Err(RpcError::new(codes::NOT_INSTALLABLE)),
        Err(None) => return Err(RpcError::new(codes::UNKNOWN_GAME)),
        Err(Some(e)) => {
            log.line(&format!("install: cannot read the library: {}", e.key()));
            return Err(RpcError::internal());
        }
    };
    if app.installed {
        return Err(RpcError::new(codes::NOT_INSTALLABLE));
    }
    let Some(link) = StoreLink::steam_install(&app.appid) else {
        return Err(RpcError::new(codes::NOT_INSTALLABLE));
    };
    match opener.open(&link) {
        Ok(()) => {
            log.line("install: the store's download was opened");
            Ok(())
        }
        Err(e) => {
            log.line(&format!(
                "install: the store could not be opened: {:?}",
                e.kind()
            ));
            Err(RpcError::new(codes::STORE_UNAVAILABLE))
        }
    }
}
