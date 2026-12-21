//! `LocalHost`: the provider host of this computer, read-only.
//!
//! The one door a provider has to the system (`HostApi`, see
//! `docs/spec/providers.md`, "The host"). Store folders are user-writable
//! (Steam's is writable by every user of the computer), so everything in
//! them is hostile, links included. The host keeps these rules:
//!
//! - **reads only**: there is no write call;
//! - **local paths only**: anything that is not
//!   `HostPath::is_local_absolute` is refused with `InvalidPath` before the
//!   path is touched; so is a Windows path with a device name in it
//!   (`C:\x\CON`, `NUL.txt`, `NUL:`), which would open a device;
//! - **Windows: no links, local drives only**. Before a path is touched,
//!   its drive must be a local one (fixed, removable, optical or RAM disk;
//!   never a network drive), and no part of it below the drive's root may
//!   be a reparse point (symbolic link, junction, mount point, or any
//!   other kind): a link could lead to a network share (Windows would send
//!   the user's credentials there) or to a pipe. Each part is looked at
//!   without following it, from the root down. A file is opened without
//!   following a reparse point, with `SECURITY_IDENTIFICATION` (a server
//!   at the other end could never act as the user), and must be a disk
//!   file (`FILE_TYPE_DISK`) on a local volume. So `stat` and reads never
//!   follow a link on Windows: a link is `InvalidPath`;
//! - **Unix: no FIFOs, devices or final links for reads**: a file is
//!   opened with `O_NOFOLLOW | O_NONBLOCK` and must be a regular file. On
//!   Unix `stat` follows links (`~/.steam/steam` is one); network file
//!   systems there are mounts the user made, not something a file can
//!   point to;
//! - **limits are counted**: at most `max_bytes + 1` bytes are ever read,
//!   whatever the size on disk says; a listing stops past `max_entries`.
//!   Reads are of local disk files only, so none waits on another program;
//! - **listings** report links (and every reparse point) as links,
//!   without following them.
//!
//! Errors carry only a kind (`HostError`), never the path.

use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::time::UNIX_EPOCH;

use asobia_api::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, RegistryKey,
    RegistryValue,
};

use crate::plain_dir::{EntryKind as PlainKind, PlainDir, PlainDirError};

/// The host of this computer. Cheap; holds no handles.
#[derive(Debug, Clone, Copy)]
pub struct LocalHost {
    os: HostOs,
}

impl Default for LocalHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalHost {
    pub fn new() -> Self {
        Self {
            os: crate::host_os(),
        }
    }

    /// The path as the system will open it, if its spelling is one the
    /// host may open.
    fn checked<'a>(&self, path: &'a HostPath) -> Result<&'a Path, HostError> {
        if !path.is_local_absolute(self.os) {
            return Err(HostError::InvalidPath);
        }
        if self.os == HostOs::Windows && has_device_name(path.as_str()) {
            return Err(HostError::InvalidPath);
        }
        Ok(Path::new(path.as_str()))
    }

    /// [`LocalHost::checked`], then what the disk says (Windows: a local
    /// drive, no reparse point on the way).
    fn on_disk<'a>(&self, path: &'a HostPath) -> Result<&'a Path, HostError> {
        let path = self.checked(path)?;
        os::check_on_disk(path)?;
        Ok(path)
    }

    /// Refuses names a walk beneath a root must not take: device names on
    /// Windows (the rest `plain_dir` refuses itself).
    fn plain_names(&self, rel: &[&str]) -> Result<(), HostError> {
        if self.os == HostOs::Windows && rel.iter().any(|name| has_device_name(name)) {
            return Err(HostError::InvalidPath);
        }
        Ok(())
    }

    /// Opens a file under the same rules as [`HostApi::read_file`], for
    /// reading parts of it (a program can be gigabytes; `game_file` reads
    /// its headers and resources only).
    pub fn open_file(&self, path: &HostPath) -> Result<fs::File, HostError> {
        let path = self.on_disk(path)?;
        os::open_regular(path)
    }
}

/// Whether a part of a Windows path is a device name, with or without an
/// extension or a colon (`CON`, `nul.txt`, `COM1`, `NUL:`, also with
/// trailing dots or spaces, which Windows drops). Opening such a path
/// opens the device. The window asks too, before it shows a picture the
/// daemon named.
pub fn has_device_name(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| {
        let stem = part.split('.').next().unwrap_or("");
        let stem = stem.trim_end_matches([' ', '.', ':']).to_ascii_uppercase();
        matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
            || ((stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(&stem[3..], "\u{b9}" | "\u{b2}" | "\u{b3}"))
    })
}

fn io_error(error: &io::Error) -> HostError {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => HostError::NotFound,
        io::ErrorKind::PermissionDenied => HostError::AccessDenied,
        io::ErrorKind::InvalidInput => HostError::InvalidPath,
        _ => HostError::Io,
    }
}

/// The whole file, refused past `max_bytes` (counted while reading: one
/// byte more than allowed tells a file that grew past the limit).
fn read_bounded(file: fs::File, max_bytes: u64) -> Result<Vec<u8>, HostError> {
    let meta = file.metadata().map_err(|e| io_error(&e))?;
    if meta.len() > max_bytes {
        return Err(HostError::TooLarge);
    }
    let mut out = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| io_error(&e))?;
    if out.len() as u64 > max_bytes {
        return Err(HostError::TooLarge);
    }
    Ok(out)
}

fn unix_secs(time: Option<std::time::SystemTime>) -> Option<i64> {
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok())
}

/// The nanoseconds within the second of `time`, where the system gives them.
fn sub_second(time: Option<std::time::SystemTime>) -> Option<u32> {
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.subsec_nanos())
}

/// A walk's failure in the host's words: a link or a name that is not
/// plain is an invalid path, as the plain calls say for a link.
fn plain_error(error: PlainDirError) -> HostError {
    match error {
        PlainDirError::NotFound => HostError::NotFound,
        PlainDirError::Link | PlainDirError::BadName | PlainDirError::WrongKind => {
            HostError::InvalidPath
        }
        PlainDirError::InUse => HostError::AccessDenied,
        PlainDirError::TooMany => HostError::TooManyEntries,
        _ => HostError::Io,
    }
}

impl HostApi for LocalHost {
    fn os(&self) -> HostOs {
        self.os
    }

    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        os::known_dir(which)
            .and_then(|dir| dir.into_os_string().into_string().ok())
            .map(HostPath::new)
            .ok_or(HostError::NotSupported)
    }

    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        let path = self.on_disk(path)?;
        let meta = os::stat(path)?;
        let kind = if meta.is_dir() {
            EntryKind::Dir
        } else if meta.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        let modified = meta.modified().ok();
        Ok(FsStat {
            kind,
            size: if kind == EntryKind::File {
                meta.len()
            } else {
                0
            },
            modified_unix: unix_secs(modified),
            modified_nanos: sub_second(modified),
        })
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let dir = self.on_disk(dir)?;
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).map_err(|e| io_error(&e))? {
            let entry = entry.map_err(|e| io_error(&e))?;
            if out.len() >= max_entries as usize {
                return Err(HostError::TooManyEntries);
            }
            // Names that are not Unicode are left out (the contract's rule).
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            out.push(DirEntry {
                name,
                kind: os::entry_kind(&entry),
            });
        }
        Ok(out)
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        let path = self.on_disk(path)?;
        let file = os::open_regular(path)?;
        read_bounded(file, max_bytes)
    }

    // The `*_within` calls walk from the root by handle (`plain_dir`): each
    // name is opened relative to its parent's handle, any link or reparse
    // point is refused, and the bytes come from the handle that was opened.
    // Nothing a name spells can lead outside the root. Device names are
    // refused as in every other call (`CON` is no file to the plugin).

    fn stat_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        let root = self.on_disk(root)?;
        self.plain_names(rel)?;
        let Some((last, parents)) = rel.split_last() else {
            PlainDir::open_beneath(root, &[]).map_err(plain_error)?;
            return Ok(FsStat {
                kind: EntryKind::Dir,
                size: 0,
                modified_unix: None,
                modified_nanos: None,
            });
        };
        let parent = PlainDir::open_beneath(root, parents).map_err(plain_error)?;
        match parent.open_file(last) {
            Ok(file) => {
                let meta = file.metadata().map_err(|e| io_error(&e))?;
                Ok(FsStat {
                    kind: EntryKind::File,
                    size: meta.len(),
                    modified_unix: unix_secs(meta.modified().ok()),
                    modified_nanos: sub_second(meta.modified().ok()),
                })
            }
            Err(PlainDirError::WrongKind) => {
                parent.open_child(last).map_err(plain_error)?;
                Ok(FsStat {
                    kind: EntryKind::Dir,
                    size: 0,
                    modified_unix: None,
                    modified_nanos: None,
                })
            }
            Err(e) => Err(plain_error(e)),
        }
    }

    fn list_dir_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_entries: u32,
    ) -> Result<Vec<DirEntry>, HostError> {
        let root = self.on_disk(root)?;
        self.plain_names(rel)?;
        let dir = PlainDir::open_beneath(root, rel).map_err(plain_error)?;
        let entries = dir
            .entries_up_to(max_entries as usize)
            .map_err(plain_error)?;
        Ok(entries
            .into_iter()
            .map(|e| DirEntry {
                name: e.name,
                kind: match e.kind {
                    PlainKind::File => EntryKind::File,
                    PlainKind::Dir => EntryKind::Dir,
                    PlainKind::Link => EntryKind::Link,
                    PlainKind::Other => EntryKind::Other,
                },
            })
            .collect())
    }

    fn read_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        let root = self.on_disk(root)?;
        self.plain_names(rel)?;
        let (last, parents) = rel.split_last().ok_or(HostError::InvalidPath)?;
        let parent = PlainDir::open_beneath(root, parents).map_err(plain_error)?;
        let file = parent.open_file(last).map_err(plain_error)?;
        read_bounded(file, max_bytes)
    }

    fn stat_single_file_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        let root = self.on_disk(root)?;
        self.plain_names(rel)?;
        let (last, parents) = rel.split_last().ok_or(HostError::InvalidPath)?;
        let parent = PlainDir::open_beneath(root, parents).map_err(plain_error)?;
        match parent.open_single_file(last) {
            Ok(file) => {
                let meta = file.metadata().map_err(|e| io_error(&e))?;
                Ok(FsStat {
                    kind: EntryKind::File,
                    size: meta.len(),
                    modified_unix: unix_secs(meta.modified().ok()),
                    modified_nanos: sub_second(meta.modified().ok()),
                })
            }
            Err(PlainDirError::WrongKind) => {
                parent.open_child(last).map_err(plain_error)?;
                Ok(FsStat {
                    kind: EntryKind::Dir,
                    size: 0,
                    modified_unix: None,
                    modified_nanos: None,
                })
            }
            Err(e) => Err(plain_error(e)),
        }
    }

    fn read_single_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        let root = self.on_disk(root)?;
        self.plain_names(rel)?;
        let (last, parents) = rel.split_last().ok_or(HostError::InvalidPath)?;
        let parent = PlainDir::open_beneath(root, parents).map_err(plain_error)?;
        let file = parent.open_single_file(last).map_err(plain_error)?;
        read_bounded(file, max_bytes)
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        os::read_registry(key)
    }
}

#[cfg(windows)]
mod os {
    use std::fs::{self, File, OpenOptions};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::ptr;

    use asobia_api::{EntryKind, HostError, KnownDir, RegistryHive, RegistryKey, RegistryValue};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_TYPE_DISK, GetDriveTypeW,
        GetFileType, GetFinalPathNameByHandleW, SECURITY_IDENTIFICATION, VOLUME_NAME_DOS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_QWORD, REG_SZ, RRF_RT_REG_DWORD,
        RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_LocalAppData, FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles,
        FOLDERID_ProgramFilesX86,
    };

    use super::io_error;

    /// The most a registry value may be: the values providers read are
    /// short paths and numbers.
    const MAX_VALUE_BYTES: u32 = 64 * 1024;

    /// `GetDriveTypeW` answers for drives a file may live on: removable,
    /// fixed, optical, RAM disk. Not: unknown (0), no root (1), network (4).
    const LOCAL_DRIVES: [u32; 4] = [2, 3, 5, 6];

    fn is_reparse(meta: &fs::Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    /// The drive is local, and no part of the path below its root is a
    /// reparse point. Each part is looked at without following it, from
    /// the root down, so no link on the way is ever followed.
    pub(super) fn check_on_disk(path: &Path) -> Result<(), HostError> {
        let text = path.to_str().ok_or(HostError::InvalidPath)?;
        // `is_local_absolute` made sure of `X:\` or `X:/`.
        let root = text.get(..2).ok_or(HostError::InvalidPath)?.to_owned() + "\\";
        let wide_root = wide(&root)?;
        // SAFETY: a NUL-terminated root path.
        let drive = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
        if !LOCAL_DRIVES.contains(&drive) {
            return Err(HostError::InvalidPath);
        }
        let mut current = PathBuf::from(&root);
        let rest = text.get(3..).unwrap_or("");
        for part in rest
            .split(['/', '\\'])
            .filter(|p| !p.is_empty() && *p != ".")
        {
            current.push(part);
            let meta = fs::symlink_metadata(&current).map_err(|e| io_error(&e))?;
            if is_reparse(&meta) {
                return Err(HostError::InvalidPath);
            }
        }
        Ok(())
    }

    /// The path itself (checked by `check_on_disk`: no reparse point).
    pub(super) fn stat(path: &Path) -> Result<fs::Metadata, HostError> {
        let meta = fs::symlink_metadata(path).map_err(|e| io_error(&e))?;
        if is_reparse(&meta) {
            return Err(HostError::InvalidPath);
        }
        Ok(meta)
    }

    /// Every reparse point is a link to the provider, whatever its kind.
    pub(super) fn entry_kind(entry: &fs::DirEntry) -> EntryKind {
        match entry.metadata() {
            Ok(meta) if is_reparse(&meta) => EntryKind::Link,
            Ok(meta) if meta.is_dir() => EntryKind::Dir,
            Ok(meta) if meta.is_file() => EntryKind::File,
            _ => EntryKind::Other,
        }
    }

    /// Opens a regular disk file on a local volume, without following a
    /// reparse point and with `SECURITY_IDENTIFICATION`.
    pub(super) fn open_regular(path: &Path) -> Result<File, HostError> {
        // Looked at first, so a folder is refused as one; the open handle
        // is checked again below.
        if !stat(path)?.is_file() {
            return Err(HostError::InvalidPath);
        }
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(path)
            .map_err(|e| io_error(&e))?;
        let handle = file.as_raw_handle();
        // SAFETY: a valid handle owned by `file`.
        if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
            return Err(HostError::InvalidPath);
        }
        let meta = file.metadata().map_err(|e| io_error(&e))?;
        if is_reparse(&meta) || !meta.is_file() {
            return Err(HostError::InvalidPath);
        }
        if !on_local_volume(&file)? {
            return Err(HostError::InvalidPath);
        }
        Ok(file)
    }

    /// Whether the open file lives on a drive letter's volume, not on a
    /// network share (`\\?\UNC\...`), whatever path led there.
    fn on_local_volume(file: &File) -> Result<bool, HostError> {
        let mut buffer = vec![0u16; 1024];
        loop {
            let len = u32::try_from(buffer.len()).map_err(|_| HostError::Io)?;
            // SAFETY: a valid handle; `buffer` has room for `len` units.
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    file.as_raw_handle(),
                    buffer.as_mut_ptr(),
                    len,
                    VOLUME_NAME_DOS,
                )
            } as usize;
            if n == 0 {
                return Err(HostError::Io);
            }
            if n < buffer.len() {
                let path = String::from_utf16_lossy(&buffer[..n]);
                let rest = path.strip_prefix(r"\\?\").unwrap_or(&path);
                let bytes = rest.as_bytes();
                return Ok(bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && bytes[2] == b'\\');
            }
            if buffer.len() >= 1 << 16 {
                return Err(HostError::Io);
            }
            buffer.resize(n + 1, 0);
        }
    }

    pub(super) fn known_dir(which: KnownDir) -> Option<PathBuf> {
        let id = match which {
            KnownDir::Home => &FOLDERID_Profile,
            KnownDir::ProgramFilesX86 => &FOLDERID_ProgramFilesX86,
            KnownDir::ProgramFiles => &FOLDERID_ProgramFiles,
            KnownDir::ProgramData => &FOLDERID_ProgramData,
            KnownDir::LocalAppData => &FOLDERID_LocalAppData,
        };
        crate::known_folders::windows_known_folder(id)
    }

    pub(super) fn read_registry(key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        let hive = match key.hive {
            RegistryHive::CurrentUser => HKEY_CURRENT_USER,
            RegistryHive::LocalMachine => HKEY_LOCAL_MACHINE,
        };
        let subkey = wide(&key.path)?;
        let value = wide(&key.value)?;
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_DWORD | RRF_RT_REG_QWORD;
        let mut size = 0u32;
        let mut kind = 0u32;
        // SAFETY: both names are NUL-terminated; a null buffer only asks
        // for the type and size.
        let code = unsafe {
            RegGetValueW(
                hive,
                subkey.as_ptr(),
                value.as_ptr(),
                flags,
                &mut kind,
                ptr::null_mut(),
                &mut size,
            )
        };
        match code {
            ERROR_SUCCESS => {}
            ERROR_FILE_NOT_FOUND => return Ok(None),
            // A value of another type (binary, several strings).
            _ => return Err(HostError::Io),
        }
        if size > MAX_VALUE_BYTES {
            return Err(HostError::TooLarge);
        }
        // u64 elements: aligned for the numbers, room for UTF-16.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let mut size = u32::try_from(buffer.len() * 8).map_err(|_| HostError::Io)?;
        // SAFETY: `buffer` has room for `size` bytes.
        let code = unsafe {
            RegGetValueW(
                hive,
                subkey.as_ptr(),
                value.as_ptr(),
                flags,
                &mut kind,
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        match code {
            ERROR_SUCCESS => {}
            ERROR_FILE_NOT_FOUND => return Ok(None),
            // It grew between the two calls; the next scan reads it.
            ERROR_MORE_DATA => return Err(HostError::Io),
            _ => return Err(HostError::Io),
        }
        let bytes: Vec<u8> = buffer.iter().flat_map(|w| w.to_le_bytes()).collect();
        let bytes = bytes.get(..size as usize).ok_or(HostError::Io)?;
        Ok(Some(match kind {
            REG_SZ => {
                let units: Vec<u16> = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&u| u != 0)
                    .collect();
                RegistryValue::String(String::from_utf16(&units).map_err(|_| HostError::Io)?)
            }
            REG_DWORD => {
                let raw: [u8; 4] = bytes.try_into().map_err(|_| HostError::Io)?;
                RegistryValue::U32(u32::from_le_bytes(raw))
            }
            REG_QWORD => {
                let raw: [u8; 8] = bytes.try_into().map_err(|_| HostError::Io)?;
                RegistryValue::U64(u64::from_le_bytes(raw))
            }
            _ => return Err(HostError::Io),
        }))
    }

    fn wide(text: &str) -> Result<Vec<u16>, HostError> {
        if text.contains('\0') {
            return Err(HostError::InvalidPath);
        }
        Ok(text.encode_utf16().chain(Some(0)).collect())
    }
}

#[cfg(not(windows))]
mod os {
    use std::fs::{self, File, OpenOptions};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use asobia_api::{EntryKind, HostError, KnownDir, RegistryKey, RegistryValue};

    use super::io_error;

    pub(super) fn check_on_disk(_path: &Path) -> Result<(), HostError> {
        Ok(())
    }

    /// A final link is not followed (`InvalidPath`), as on Windows: what `stat` says
    /// is the path itself, never where a link would lead. Links on the way to it are
    /// the system's (`~/.steam/steam/steamapps` is reached through `steam`).
    ///
    /// The last name is the path's last real part: `link/` and `link/.` would make the
    /// system follow `link`, so trailing separators and `.` parts are dropped first
    /// (`Path::components` does that), and a path that ends in `..` is refused.
    pub(super) fn stat(path: &Path) -> Result<fs::Metadata, HostError> {
        use std::path::Component;
        let clean: PathBuf = path.components().collect();
        match clean.components().next_back() {
            Some(Component::Normal(_)) | Some(Component::RootDir) => {}
            _ => return Err(HostError::InvalidPath),
        }
        let meta = fs::symlink_metadata(&clean).map_err(|e| io_error(&e))?;
        if meta.file_type().is_symlink() {
            return Err(HostError::InvalidPath);
        }
        Ok(meta)
    }

    pub(super) fn entry_kind(entry: &fs::DirEntry) -> EntryKind {
        match entry.file_type() {
            Ok(t) if t.is_symlink() => EntryKind::Link,
            Ok(t) if t.is_dir() => EntryKind::Dir,
            Ok(t) if t.is_file() => EntryKind::File,
            _ => EntryKind::Other,
        }
    }

    /// Opens without following a final link and without waiting on a FIFO;
    /// only a regular file is kept.
    pub(super) fn open_regular(path: &Path) -> Result<File, HostError> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)
            .map_err(|e| match e.raw_os_error() {
                Some(libc::ELOOP) => HostError::InvalidPath,
                _ => io_error(&e),
            })?;
        if !file.metadata().map_err(|e| io_error(&e))?.is_file() {
            return Err(HostError::InvalidPath);
        }
        Ok(file)
    }

    pub(super) fn known_dir(which: KnownDir) -> Option<PathBuf> {
        match which {
            KnownDir::Home => std::env::home_dir().filter(|h| h.is_absolute()),
            // Epic's new launcher keeps its data here on Windows; where it (or a
            // store like it) keeps it on Linux is not known yet.
            KnownDir::ProgramFilesX86
            | KnownDir::ProgramFiles
            | KnownDir::ProgramData
            | KnownDir::LocalAppData => None,
        }
    }

    pub(super) fn read_registry(_key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        Err(HostError::NotSupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(p: &Path) -> HostPath {
        HostPath::new(p.to_str().unwrap())
    }

    #[test]
    fn only_local_paths_are_touched() {
        let host = LocalHost::new();
        for odd in [
            r"\\server\share\steam",
            "//server/share/steam",
            r"\\?\C:\Steam",
            r"\\.\pipe\x",
            "relative/steam",
            "",
            "/srv/../etc/passwd",
        ] {
            let p = HostPath::new(odd);
            assert_eq!(host.stat(&p), Err(HostError::InvalidPath), "{odd}");
            assert_eq!(host.read_file(&p, 10), Err(HostError::InvalidPath), "{odd}");
            assert_eq!(host.list_dir(&p, 10), Err(HostError::InvalidPath), "{odd}");
        }
    }

    #[test]
    fn device_names_are_refused_on_windows() {
        for device in [
            r"C:\x\CON",
            r"C:\x\nul.txt",
            r"C:\x\COM1",
            r"C:\x\lpt9.log",
            r"C:\x\AUX . ",
            r"C:\x\com¹",
            r"C:\x\NUL:",
            r"C:\x\CON:",
            r"C:\x\COM1:",
            r"C:\x\nul:.txt",
        ] {
            assert!(has_device_name(device), "{device}");
        }
        for fine in [
            r"C:\x\CONFIG",
            r"C:\x\console.txt",
            r"C:\x\COM10",
            r"C:\Steam",
        ] {
            assert!(!has_device_name(fine), "{fine}");
        }
    }

    #[test]
    fn files_folders_and_limits() {
        let host = LocalHost::new();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.vdf");
        fs::write(&file, b"0123456789").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        assert_eq!(host.read_file(&path(&file), 10).unwrap(), b"0123456789");
        assert_eq!(host.read_file(&path(&file), 9), Err(HostError::TooLarge));
        assert_eq!(host.stat(&path(&file)).unwrap().size, 10);
        assert_eq!(host.stat(&path(dir.path())).unwrap().kind, EntryKind::Dir);
        assert_eq!(
            host.read_file(&path(dir.path()), 10),
            Err(HostError::InvalidPath),
            "a folder is not a file"
        );
        let mut names = host.list_dir(&path(dir.path()), 10).unwrap();
        names.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            names,
            [
                DirEntry {
                    name: "a.vdf".into(),
                    kind: EntryKind::File
                },
                DirEntry {
                    name: "sub".into(),
                    kind: EntryKind::Dir
                },
            ]
        );
        assert_eq!(
            host.list_dir(&path(dir.path()), 1),
            Err(HostError::TooManyEntries)
        );
        let missing = dir.path().join("missing");
        assert_eq!(host.stat(&path(&missing)), Err(HostError::NotFound));
        assert_eq!(host.read_file(&path(&missing), 1), Err(HostError::NotFound));
    }

    #[test]
    fn known_dirs_and_the_registry() {
        let host = LocalHost::new();
        let home = host.known_dir(KnownDir::Home).unwrap();
        assert!(home.is_local_absolute(host.os()));
        let missing = RegistryKey {
            hive: asobia_api::RegistryHive::CurrentUser,
            path: r"Software\Asobia\Tests\Surely\Missing".into(),
            value: "Nothing".into(),
        };
        match host.os() {
            HostOs::Windows => {
                assert!(host.known_dir(KnownDir::ProgramFiles).is_ok());
                assert!(host.known_dir(KnownDir::ProgramData).is_ok());
                let local = host.known_dir(KnownDir::LocalAppData).unwrap();
                assert!(local.is_local_absolute(host.os()));
                assert_ne!(local, home, "the local app data is a folder of its own");
                assert_eq!(host.read_registry(&missing), Ok(None));
            }
            _ => {
                assert_eq!(
                    host.known_dir(KnownDir::ProgramFiles),
                    Err(HostError::NotSupported)
                );
                assert_eq!(
                    host.known_dir(KnownDir::ProgramData),
                    Err(HostError::NotSupported)
                );
                assert_eq!(
                    host.known_dir(KnownDir::LocalAppData),
                    Err(HostError::NotSupported)
                );
                assert_eq!(host.read_registry(&missing), Err(HostError::NotSupported));
            }
        }
    }

    /// A hard link is one file under two plain names: the walk for one exact
    /// file refuses it, whichever name is asked.
    #[test]
    fn a_single_file_with_another_name_is_refused() {
        let host = LocalHost::new();
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("launcher");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("device.json"), b"secret").unwrap();
        std::fs::hard_link(data.join("device.json"), data.join("installations.jsonl")).unwrap();
        let root = path(dir.path());
        let rel = ["launcher", "installations.jsonl"];
        assert_eq!(
            host.read_single_file_within(&root, &rel, 100),
            Err(HostError::InvalidPath)
        );
        assert_eq!(
            host.stat_single_file_within(&root, &rel),
            Err(HostError::InvalidPath)
        );
        std::fs::remove_file(data.join("device.json")).unwrap();
        assert_eq!(
            host.read_single_file_within(&root, &rel, 100).unwrap(),
            b"secret"
        );
        assert_eq!(host.stat_single_file_within(&root, &rel).unwrap().size, 6);
        assert_eq!(
            host.stat_single_file_within(&root, &["launcher"])
                .unwrap()
                .kind,
            EntryKind::Dir
        );
        assert_eq!(
            host.read_single_file_within(&root, &[], 100),
            Err(HostError::InvalidPath)
        );
    }

    /// Real links in a temporary folder: a junction (any user may make
    /// one) and, where this account may, symbolic links, also one to a
    /// pipe. None is followed: the host refuses them, and a listing shows
    /// them as links.
    #[cfg(windows)]
    #[test]
    fn windows_links_and_junctions_are_never_followed() {
        use std::process::Command;
        let host = LocalHost::new();
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        fs::write(real.join("cover.jpg"), b"x").unwrap();
        let junction = dir.path().join("junction");
        let made = Command::new(
            Path::new(&std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe"),
        )
        .args(["/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&real)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
        assert!(made.success(), "a junction needs no privilege");
        let through = junction.join("cover.jpg");
        assert_eq!(
            host.read_file(&path(&through), 10),
            Err(HostError::InvalidPath)
        );
        assert_eq!(host.stat(&path(&through)), Err(HostError::InvalidPath));
        assert_eq!(host.stat(&path(&junction)), Err(HostError::InvalidPath));
        assert_eq!(
            host.list_dir(&path(&junction), 10),
            Err(HostError::InvalidPath)
        );
        let listed = host.list_dir(&path(dir.path()), 10).unwrap();
        let kind = |name: &str| listed.iter().find(|e| e.name == name).map(|e| e.kind);
        assert_eq!(kind("junction"), Some(EntryKind::Link));
        assert_eq!(kind("real"), Some(EntryKind::Dir));
        assert_eq!(
            host.read_file(&path(&real.join("cover.jpg")), 10).unwrap(),
            b"x"
        );

        // Symbolic links need Developer Mode or a privilege; without them
        // this part cannot be made here and is skipped, saying so.
        let file_link = dir.path().join("file-link.jpg");
        let pipe_link = dir.path().join("pipe-link");
        let to_file = std::os::windows::fs::symlink_file(real.join("cover.jpg"), &file_link);
        let to_pipe = std::os::windows::fs::symlink_file(r"\\.\pipe\asobia-test-none", &pipe_link);
        match (to_file, to_pipe) {
            (Ok(()), Ok(())) => {
                assert_eq!(
                    host.read_file(&path(&file_link), 10),
                    Err(HostError::InvalidPath)
                );
                assert_eq!(host.stat(&path(&file_link)), Err(HostError::InvalidPath));
                assert_eq!(
                    host.read_file(&path(&pipe_link), 10),
                    Err(HostError::InvalidPath)
                );
            }
            _ => eprintln!("skipped: this account may not make symbolic links"),
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_final_links_and_fifos_are_not_read() {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let host = LocalHost::new();
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.vdf");
        fs::write(&real, b"x").unwrap();
        let link = dir.path().join("link.vdf");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            host.read_file(&path(&link), 10),
            Err(HostError::InvalidPath)
        );
        // `stat` does not follow a final link either; the real file answers.
        assert_eq!(host.stat(&path(&link)), Err(HostError::InvalidPath));
        assert_eq!(host.stat(&path(&real)).unwrap().kind, EntryKind::File);
        // A link to a folder, spelled with a trailing `/` or `/.`: still not followed.
        let real_dir = dir.path().join("real-dir");
        fs::create_dir(&real_dir).unwrap();
        let dir_link = dir.path().join("dir-link");
        std::os::unix::fs::symlink(&real_dir, &dir_link).unwrap();
        let spelled = |tail: &str| HostPath::new(format!("{}{tail}", dir_link.to_str().unwrap()));
        for tail in ["", "/", "/.", "//", "/./"] {
            assert_eq!(
                host.stat(&spelled(tail)),
                Err(HostError::InvalidPath),
                "{tail:?}"
            );
        }
        assert_eq!(host.stat(&spelled("/..")), Err(HostError::InvalidPath));
        assert_eq!(host.stat(&path(&real_dir)).unwrap().kind, EntryKind::Dir);
        let fifo = dir.path().join("fifo");
        let name = CString::new(fifo.as_os_str().as_bytes()).unwrap();
        // SAFETY: a NUL-terminated path.
        assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
        assert_eq!(
            host.read_file(&path(&fifo), 10),
            Err(HostError::InvalidPath)
        );
        let listed = host.list_dir(&path(dir.path()), 10).unwrap();
        assert!(
            listed
                .iter()
                .any(|e| e.name == "link.vdf" && e.kind == EntryKind::Link)
        );
    }
}
