//! The provider's host for the command line: the system's name and `stat`,
//! nothing else.
//!
//! The manual provider needs only those two (is the program there, is the
//! folder there). A full host (folder listings, file reads, the registry,
//! with the rules of `HostApi`) belongs in `asobia-platform` and comes with
//! the daemon and the Steam library scan; until then every other call
//! answers `not_supported`, so no provider can read anything through here.

use std::io;
use std::path::Path;
use std::time::UNIX_EPOCH;

use asobia_api::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, RegistryKey,
    RegistryValue,
};

/// See the module docs.
pub struct StatOnlyHost {
    os: HostOs,
}

impl StatOnlyHost {
    pub fn new() -> Self {
        Self {
            os: asobia_platform::host_os(),
        }
    }
}

impl HostApi for StatOnlyHost {
    fn os(&self) -> HostOs {
        self.os
    }

    fn known_dir(&self, _which: KnownDir) -> Result<HostPath, HostError> {
        Err(HostError::NotSupported)
    }

    /// Follows links, like opening the path would. Only local absolute
    /// paths are looked at (`HostApi`'s rule): a network share is refused
    /// without touching it.
    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        if !path.is_local_absolute(self.os) {
            return Err(HostError::InvalidPath);
        }
        let meta = std::fs::metadata(Path::new(path.as_str())).map_err(host_error)?;
        let kind = if meta.is_file() {
            EntryKind::File
        } else if meta.is_dir() {
            EntryKind::Dir
        } else {
            EntryKind::Other
        };
        let since = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        Ok(FsStat {
            kind,
            size: if meta.is_file() { meta.len() } else { 0 },
            modified_unix: since.and_then(|d| i64::try_from(d.as_secs()).ok()),
            modified_nanos: since.map(|d| d.subsec_nanos()),
        })
    }

    fn list_dir(&self, _dir: &HostPath, _max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        Err(HostError::NotSupported)
    }

    fn read_file(&self, _path: &HostPath, _max_bytes: u64) -> Result<Vec<u8>, HostError> {
        Err(HostError::NotSupported)
    }

    fn read_registry(&self, _key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        Err(HostError::NotSupported)
    }
}

fn host_error(err: io::Error) -> HostError {
    match err.kind() {
        io::ErrorKind::NotFound => HostError::NotFound,
        io::ErrorKind::PermissionDenied => HostError::AccessDenied,
        _ => HostError::Io,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_paths_are_looked_at() {
        let host = StatOnlyHost::new();
        for odd in [
            r"\\server\share\game.exe",
            "//server/share/game",
            "relative/game",
            "",
        ] {
            assert_eq!(
                host.stat(&HostPath::new(odd)),
                Err(HostError::InvalidPath),
                "{odd}"
            );
        }
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("game.exe");
        std::fs::write(&file, b"MZ").unwrap();
        let path = |p: &Path| HostPath::new(p.to_str().unwrap());
        assert_eq!(host.stat(&path(&file)).unwrap().kind, EntryKind::File);
        assert_eq!(host.stat(&path(dir.path())).unwrap().kind, EntryKind::Dir);
        assert_eq!(
            host.stat(&path(&dir.path().join("missing"))),
            Err(HostError::NotFound)
        );
        assert_eq!(
            host.read_file(&path(&file), 10),
            Err(HostError::NotSupported)
        );
    }
}
