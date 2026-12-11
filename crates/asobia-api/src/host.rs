//! `HostApi`: the only door a provider has to the outside world.
//!
//! A provider never calls `std::fs`, the registry or the network itself.
//! It asks the host, and the host answers or refuses. That gives two
//! things at once: provider tests run on a fake host with files in memory
//! (no Windows, no real Steam), and a plugin later gets exactly the same
//! door, checked the same way.
//!
//! The v0.1 door is read-only on purpose. Principle 4 says Asobia never
//! writes into a store client's folders, and the easiest way to keep that
//! promise is to have no write call at all.

use serde::{Deserialize, Serialize};

use crate::path::HostPath;

/// The operating system the host runs on. Providers need it to know where
/// a store lives and whether the registry exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostOs {
    Windows,
    Linux,
    MacOs,
}

/// Folders the host can name without a provider guessing at environment
/// variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnownDir {
    /// The user's home folder.
    Home,
    /// `Program Files (x86)` on Windows.
    ProgramFilesX86,
    /// `Program Files` on Windows.
    ProgramFiles,
    /// `ProgramData` on Windows: the machine-wide data folder where stores
    /// such as Epic keep their install lists.
    ProgramData,
    /// The user's local application data on Windows (`%LOCALAPPDATA%`,
    /// `FOLDERID_LocalAppData`): where the new Epic launcher keeps its
    /// install list. Added with plugin protocol 1.1; not known on Linux yet.
    LocalAppData,
}

/// What a directory entry is. A listing reports links as links; `stat` of
/// a path whose last part is a link answers `InvalidPath` (links on the way
/// to it are followed: on Linux, `~/.steam/steam` itself is a link).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Dir,
    /// A symbolic link, a junction or another reparse point.
    Link,
    /// Anything else (a device, a pipe).
    Other,
}

/// One entry of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirEntry {
    /// The name only, not the full path. Names that are not valid Unicode
    /// are left out of a listing by the host.
    pub name: String,
    pub kind: EntryKind,
}

/// What `stat` says about a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsStat {
    pub kind: EntryKind,
    /// Size in bytes (0 for folders).
    pub size: u64,
    /// Last change, seconds since the Unix epoch, if the host knows it.
    pub modified_unix: Option<i64>,
    /// The nanoseconds within that second, where the system keeps them (NTFS and most
    /// Linux file systems do): two writes within one second differ here. Absent from
    /// older hosts' answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified_nanos: Option<u32>,
}

/// A registry hive. Only the user's own hive is needed in v0.1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryHive {
    /// `HKEY_CURRENT_USER`.
    CurrentUser,
    /// `HKEY_LOCAL_MACHINE`.
    LocalMachine,
}

/// One value in the Windows registry: hive, key path and value name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RegistryKey {
    pub hive: RegistryHive,
    /// Key path with `\` separators, without the hive
    /// (`Software\Valve\Steam`).
    pub path: String,
    /// The value's name (`SteamPath`).
    pub value: String,
}

/// A registry value. Only the kinds providers read today.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegistryValue {
    String(String),
    U32(u32),
    U64(u64),
}

/// Why the host could not answer. The kinds carry no path or text: errors
/// end up in logs and issue reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum HostError {
    #[error("not found")]
    NotFound,
    #[error("access denied by the operating system")]
    AccessDenied,
    /// The file is bigger than the limit the caller gave.
    #[error("file is larger than the limit")]
    TooLarge,
    /// The folder has more entries than the limit the caller gave.
    #[error("folder has more entries than the limit")]
    TooManyEntries,
    /// The host cannot do this here (the registry on Linux).
    #[error("not supported on this system")]
    NotSupported,
    /// The provider has no permission for this call.
    #[error("not allowed for this provider")]
    NotAllowed,
    /// The path is not one the host accepts (empty, relative, odd).
    #[error("invalid path")]
    InvalidPath,
    /// Any other input or output error.
    #[error("input or output error")]
    Io,
    /// The call or the answer did not survive the trip over the wire.
    #[error("protocol error")]
    Protocol,
}

/// Everything a provider may ask of the outside world in v0.1.
///
/// **Synchronous on purpose.** The plan sketches `async fn`, but in v0.1
/// every call is a local file or registry read that takes microseconds to
/// milliseconds, the core runs providers on a worker thread anyway, and a
/// plain trait stays usable as `&dyn HostApi` without `async-trait` or
/// boxed futures. A plugin host later can still implement this trait by
/// blocking on its pipe; if waiting ever matters (network in a later
/// version), an async variant can sit next to this one.
///
/// # Rules every host keeps
///
/// Providers read paths that store files name (a library folder from
/// `libraryfolders.vdf`), and those files are user-writable. So the host
/// itself, not only the provider, keeps these rules:
///
/// - **Reads only.** There is no write call.
/// - **Local paths only.** Every call with a path refuses, with
///   `InvalidPath` and without touching the path, anything that is not
///   [`HostPath::is_local_absolute`]: network shares (`\\server\share`,
///   `//server/share`), device and verbatim paths (`\\?\`, `\\.\`,
///   `\??\`), relative paths and `..` parts.
/// - **Regular files only.** `read_file` refuses devices, pipes and
///   sockets (a FIFO or `/dev/zero` never ends).
/// - **Limits are counted, not trusted.** The host counts the bytes it
///   actually reads and stops past `max_bytes`, whatever size the file
///   system reported before (a file can grow in between); a listing stops
///   past `max_entries`.
/// - **Links:** listings report them without following. `stat` and
///   reads follow them, like opening the path would, unless the host
///   refuses links altogether (the Windows host refuses every reparse
///   point with `InvalidPath`: store folders are user-writable, and a link
///   could lead to a network share or a pipe).
pub trait HostApi: Send + Sync {
    /// The operating system the host runs on.
    fn os(&self) -> HostOs;

    /// A well-known folder of this computer. `NotSupported` if the system
    /// has no such folder (`ProgramFilesX86` on Linux).
    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError>;

    /// What is at `path`. A last part that is a link is not followed
    /// (`InvalidPath`); links on the way to it are. `InvalidPath` for a
    /// path that is not local and absolute.
    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError>;

    /// The entries of a folder. `TooManyEntries` if it has more than
    /// `max_entries`. `InvalidPath` for a path that is not local and
    /// absolute.
    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError>;

    /// The whole content of a regular file. `TooLarge` if more than
    /// `max_bytes` can be read from it (counted while reading).
    /// `InvalidPath` for a path that is not local and absolute, or that
    /// is not a regular file.
    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError>;

    /// A registry value, or `None` if the key or value does not exist.
    /// `NotSupported` on systems without a registry.
    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError>;

    /// [`HostApi::stat`] of `rel` inside `root`, decided by the file system:
    /// the root is opened, then each name of `rel` beneath it by handle, one
    /// at a time, refusing any link on the way (`InvalidPath`). `rel` is
    /// plain names (no separator, `.`, `..`, or `:` on Windows); empty for
    /// the root itself. Nothing outside `root` can be reached this way,
    /// whatever names a path spells. A host that cannot do this answers
    /// `NotSupported` (the default), and the caller refuses.
    fn stat_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        let _ = (root, rel);
        Err(HostError::NotSupported)
    }

    /// [`HostApi::list_dir`] of `rel` inside `root`, as [`HostApi::stat_within`].
    fn list_dir_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_entries: u32,
    ) -> Result<Vec<DirEntry>, HostError> {
        let _ = (root, rel, max_entries);
        Err(HostError::NotSupported)
    }

    /// [`HostApi::read_file`] of `rel` inside `root`, as
    /// [`HostApi::stat_within`]; the bytes come from the very handle that
    /// was opened beneath the root.
    fn read_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        let _ = (root, rel, max_bytes);
        Err(HostError::NotSupported)
    }

    /// [`HostApi::stat_within`] for a grant of one exact file (`rel` names
    /// it; never empty): a regular file is also refused (`InvalidPath`) when
    /// it has more than one name, a hard link being as plain as any name.
    /// Anything else at that name answers as in `stat_within` (a folder is
    /// a folder).
    fn stat_single_file_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        let _ = (root, rel);
        Err(HostError::NotSupported)
    }

    /// [`HostApi::read_file_within`] for a grant of one exact file, refusing
    /// a file with more than one name as [`HostApi::stat_single_file_within`].
    fn read_single_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        let _ = (root, rel, max_bytes);
        Err(HostError::NotSupported)
    }
}
