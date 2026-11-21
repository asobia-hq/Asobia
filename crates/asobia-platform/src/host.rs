//! `LocalHost`: the provider host of this computer, read-only.
//!
//! The one door a provider has to the system (`HostApi`, see
//! `docs/spec/providers.md`, "The host"). It keeps the rules written on the
//! trait:
//!
//! - **reads only**: there is no write call;
//! - **local paths only**: anything that is not
//!   `HostPath::is_local_absolute` is refused with `InvalidPath` before the
//!   path is touched; so is a Windows path with a device name in it
//!   (`C:\x\CON`, `NUL.txt`), which would open a device, not a file;
//! - **regular files only**: `read_file` opens without waiting (a FIFO on
//!   Linux would block the open) and refuses whatever is not a regular
//!   file;
//! - **limits are counted**: at most `max_bytes + 1` bytes are ever read,
//!   whatever the size on disk says; a listing stops past `max_entries`;
//! - **links**: listings report links (and Windows junctions) as links
//!   without following them; `stat` and reads follow them.
//!
//! Errors carry only a kind (`HostError`), never the path.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::time::UNIX_EPOCH;

use asobia_api::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, RegistryKey,
    RegistryValue,
};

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

    /// The path as the system will open it, if the host may open it.
    fn checked<'a>(&self, path: &'a HostPath) -> Result<&'a Path, HostError> {
        if !path.is_local_absolute(self.os) {
            return Err(HostError::InvalidPath);
        }
        if self.os == HostOs::Windows && has_device_name(path.as_str()) {
            return Err(HostError::InvalidPath);
        }
        Ok(Path::new(path.as_str()))
    }
}

/// Whether a part of a Windows path is a device name, with or without an
/// extension (`CON`, `nul.txt`, `COM1`, also with trailing dots or
/// spaces, which Windows drops). Opening such a path opens the device.
/// The window asks too, before it shows a picture the daemon named.
pub fn has_device_name(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| {
        let stem = part.split('.').next().unwrap_or("");
        let stem = stem.trim_end_matches([' ', '.']).to_ascii_uppercase();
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

fn kind_of(file_type: fs::FileType) -> EntryKind {
    if file_type.is_symlink() {
        EntryKind::Link
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else if file_type.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    }
}

/// Opens for reading without blocking on a FIFO (Linux) and without
/// following anything but the path itself.
fn open_for_read(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    os::no_wait_on_open(&mut options);
    options.open(path)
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
        let path = self.checked(path)?;
        let meta = fs::metadata(path).map_err(|e| io_error(&e))?;
        let kind = kind_of(meta.file_type());
        let modified_unix = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok());
        Ok(FsStat {
            kind,
            size: if kind == EntryKind::File {
                meta.len()
            } else {
                0
            },
            modified_unix,
        })
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let dir = self.checked(dir)?;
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
            let kind = entry.file_type().map_or(EntryKind::Other, kind_of);
            out.push(DirEntry { name, kind });
        }
        Ok(out)
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        let path = self.checked(path)?;
        // Looked at before opening: a folder, a FIFO or a device is never
        // opened. The open handle is checked again (it may have changed).
        if !fs::metadata(path).map_err(|e| io_error(&e))?.is_file() {
            return Err(HostError::InvalidPath);
        }
        let file = open_for_read(path).map_err(|e| io_error(&e))?;
        let meta = file.metadata().map_err(|e| io_error(&e))?;
        if !meta.is_file() {
            return Err(HostError::InvalidPath);
        }
        if meta.len() > max_bytes {
            return Err(HostError::TooLarge);
        }
        let mut out = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
        // One byte more than allowed tells a file that grew past the limit.
        file.take(max_bytes.saturating_add(1))
            .read_to_end(&mut out)
            .map_err(|e| io_error(&e))?;
        if out.len() as u64 > max_bytes {
            return Err(HostError::TooLarge);
        }
        Ok(out)
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        os::read_registry(key)
    }
}

#[cfg(windows)]
mod os {
    use std::fs::OpenOptions;
    use std::path::PathBuf;
    use std::ptr;

    use asobia_api::{HostError, KnownDir, RegistryHive, RegistryKey, RegistryValue};
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_DWORD, REG_QWORD, REG_SZ, RRF_RT_REG_DWORD,
        RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RegGetValueW,
    };
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Profile, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
    };

    /// The most a registry value may be: the values providers read are
    /// short paths and numbers.
    const MAX_VALUE_BYTES: u32 = 64 * 1024;

    pub(super) fn no_wait_on_open(_options: &mut OpenOptions) {
        // Opening a file never waits on Windows; devices are refused by
        // name before (`has_device_name`) and pipes by `is_local_absolute`.
    }

    pub(super) fn known_dir(which: KnownDir) -> Option<PathBuf> {
        let id = match which {
            KnownDir::Home => &FOLDERID_Profile,
            KnownDir::ProgramFilesX86 => &FOLDERID_ProgramFilesX86,
            KnownDir::ProgramFiles => &FOLDERID_ProgramFiles,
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
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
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
    use std::fs::OpenOptions;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::PathBuf;

    use asobia_api::{HostError, KnownDir, RegistryKey, RegistryValue};

    /// `O_NONBLOCK` on Linux (x86, x86-64, ARM, AArch64, RISC-V): an open
    /// of a FIFO returns at once instead of waiting for a writer. Reads of
    /// regular files are not affected.
    const O_NONBLOCK: i32 = 0o4000;

    pub(super) fn no_wait_on_open(options: &mut OpenOptions) {
        options.custom_flags(O_NONBLOCK);
    }

    pub(super) fn known_dir(which: KnownDir) -> Option<PathBuf> {
        match which {
            KnownDir::Home => std::env::home_dir().filter(|h| h.is_absolute()),
            KnownDir::ProgramFilesX86 | KnownDir::ProgramFiles => None,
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
                assert_eq!(host.read_registry(&missing), Ok(None));
            }
            _ => {
                assert_eq!(
                    host.known_dir(KnownDir::ProgramFiles),
                    Err(HostError::NotSupported)
                );
                assert_eq!(host.read_registry(&missing), Err(HostError::NotSupported));
            }
        }
    }
}
