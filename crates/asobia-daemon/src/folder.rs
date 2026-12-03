//! `game.open_folder` (protocol 1.7): shows a game's install folder in the system's
//! file manager, through the opener (`asobia_platform::opener`), never by building a
//! command line.
//!
//! The folder is the one the game's installed copy names (a Steam game: the library's
//! `steamapps/common/<installdir>`; a game added by hand: its own folder), never a path
//! the window sends. It is opened only when it is, right now, an absolute path to a
//! plain folder: a link, a junction or a file is refused (`library.folder_refused`), so
//! a link someone planted in a game's folder cannot take the file manager somewhere else.
//! The folder's own entry is what is checked; the folders above it are the user's.
//!
//! Nothing here is logged with a path: the log has no user names.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use asobia_platform::links;
use asobia_platform::opener::Opener;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;

use crate::library::Library;
use crate::log::Log;

/// Opens the folder of `game`. `library.unknown_game`; `library.not_installed` (no
/// installed copy, so no folder is known); `library.folder_missing`;
/// `library.folder_refused`; `library.folder_not_opened` when the system did not take
/// it (or the folder could not be looked at).
pub fn open_folder(
    library: &Library,
    opener: &dyn Opener,
    log: &Log,
    game: &GameId,
) -> Result<(), RpcError> {
    let dir = match library.install_dir(game) {
        Ok(Some(dir)) => dir,
        Ok(None) => return Err(RpcError::new(codes::NOT_INSTALLED)),
        Err(None) => return Err(RpcError::new(codes::UNKNOWN_GAME)),
        Err(Some(e)) => {
            log.line(&format!("folder: cannot read the library: {}", e.key()));
            return Err(RpcError::internal());
        }
    };
    let folder = plain_folder(Path::new(&dir)).inspect_err(|e| {
        log.line(&format!("folder: not opened: {}", e.kind));
    })?;
    match opener.open_folder(&folder) {
        Ok(()) => {
            log.line("folder: a game's folder was opened");
            Ok(())
        }
        Err(e) => {
            log.line(&format!(
                "folder: the file manager did not take it: {:?}",
                e.kind()
            ));
            Err(RpcError::new(codes::FOLDER_NOT_OPENED))
        }
    }
}

/// `path` when it is an absolute path to a real folder.
fn plain_folder(path: &Path) -> Result<PathBuf, RpcError> {
    if !path.is_absolute() {
        return Err(RpcError::new(codes::FOLDER_REFUSED));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if links::is_plain_dir(&meta) => Ok(path.to_path_buf()),
        Ok(_) => Err(RpcError::new(codes::FOLDER_REFUSED)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(RpcError::new(codes::FOLDER_MISSING)),
        Err(_) => Err(RpcError::new(codes::FOLDER_NOT_OPENED)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(result: Result<PathBuf, RpcError>) -> String {
        result.unwrap_err().kind
    }

    #[test]
    fn only_an_absolute_plain_folder_passes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("Game");
        fs::create_dir(&folder).unwrap();
        assert_eq!(plain_folder(&folder).unwrap(), folder);

        assert_eq!(
            kind(plain_folder(&dir.path().join("Gone"))),
            "library.folder_missing"
        );
        let file = dir.path().join("file.txt");
        fs::write(&file, b"x").unwrap();
        assert_eq!(kind(plain_folder(&file)), "library.folder_refused");
        assert_eq!(
            kind(plain_folder(Path::new("Game"))),
            "library.folder_refused"
        );
        assert_eq!(kind(plain_folder(Path::new(""))), "library.folder_refused");
    }

    #[test]
    fn a_link_to_a_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("Real");
        fs::create_dir(&real).unwrap();
        let link = dir.path().join("Link");
        if links::make_dir_link(&real, &link).is_err() {
            return; // the system does not let this test make a link
        }
        assert_eq!(kind(plain_folder(&link)), "library.folder_refused");
        assert!(plain_folder(&real).is_ok());
    }
}
