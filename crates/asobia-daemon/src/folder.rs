//! `game.open_folder` (protocol 1.7): shows a game's install folder in the system's
//! file manager, through the opener (`asobia_platform::opener`), never by building a
//! command line.
//!
//! The folder is the one the game's installed copy names (a Steam game: the library's
//! `steamapps/common/<installdir>`; a game added by hand: its own folder), never a path
//! the window sends. It is opened only when it is, right now, an absolute path to a
//! plain folder: a link, a junction or a file is refused (`library.folder_refused`), so
//! a link someone planted in a game's folder cannot take the file manager somewhere else.
//! The folder's own entry is what is checked; the folders above it are the user's: a junction
//! on the way (a Steam library moved to another drive) stays allowed, on purpose.
//!
//! Before the disk is touched the path must be on this computer's own drives (the policy of
//! `add.not_local`, `asobia_platform::game_file::is_plain_local_path`): a game's folder can
//! come from `games.json`, and a network share or a device path would make Windows talk to
//! another machine (and send the user's credentials) just by looking at it. A last part that
//! ends in a class id (`Demo.{645FF040-...}`) is refused too: the Shell shows such a folder as
//! the namespace the id names (the Recycle Bin, say), not as the folder. A `desktop.ini`
//! that redirects a folder needs a registered extension (a registry write), so it is out of
//! reach here and not checked. The Windows opener fixes the Shell's class to `Folder`, so a
//! program swapped in for the folder after the check is never run.
//!
//! Nothing here is logged with a path: the log has no user names.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use asobia_platform::game_file::is_plain_local_path;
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
    let local = path.to_str().is_some_and(is_plain_local_path);
    if !local || ends_in_class_id(path) {
        return Err(RpcError::new(codes::FOLDER_REFUSED));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if links::is_plain_dir(&meta) => Ok(path.to_path_buf()),
        Ok(_) => Err(RpcError::new(codes::FOLDER_REFUSED)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err(RpcError::new(codes::FOLDER_MISSING)),
        Err(_) => Err(RpcError::new(codes::FOLDER_NOT_OPENED)),
    }
}

/// The last part's extension is a class id in braces (`Demo.{645FF040-5081-101B-9F08-00AA002F954E}`).
fn ends_in_class_id(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    let Some(id) = ext.strip_prefix('{').and_then(|e| e.strip_suffix('}')) else {
        return false;
    };
    // 8-4-4-4-12 hexadecimal digits.
    let groups: Vec<&str> = id.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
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
    fn a_network_share_or_a_device_path_is_refused_before_the_disk_is_touched() {
        for odd in [
            r"\\server\share\Demo",
            "//server/share/Demo",
            r"\\?\C:\Games\Demo",
            r"\\.\C:\Games\Demo",
            r"\??\C:\Games\Demo",
            r"C:\Games\..\Demo",
            r"C:\Games\Demo:stream",
        ] {
            assert_eq!(
                kind(plain_folder(Path::new(odd))),
                "library.folder_refused",
                "{odd}"
            );
        }
    }

    #[test]
    fn a_name_ending_in_a_class_id_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir
            .path()
            .join("Demo.{645FF040-5081-101B-9F08-00AA002F954E}");
        fs::create_dir(&bin).unwrap();
        assert_eq!(kind(plain_folder(&bin)), "library.folder_refused");
        // Braces that are not a class id are an ordinary name.
        let plain = dir.path().join("Demo.{not-an-id}");
        fs::create_dir(&plain).unwrap();
        assert!(plain_folder(&plain).is_ok());
        assert!(ends_in_class_id(Path::new(
            "x.{645ff040-5081-101b-9f08-00aa002f954e}"
        )));
        assert!(!ends_in_class_id(Path::new(
            "{645FF040-5081-101B-9F08-00AA002F954E}"
        )));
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
