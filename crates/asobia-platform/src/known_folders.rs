//! Where this computer keeps the folders that save rules start from:
//! `%APPDATA%`, Documents, `~/.local/share` and so on.
//!
//! The values come from the OS, not from gluing strings together: on
//! Windows, Documents can be moved to another drive or into OneDrive, and
//! only `SHGetKnownFolderPath` knows where it is now.
//!
//! The result is plain data. The save engine (`asobia-saves`) does not
//! depend on this crate; whoever wires the two together copies these paths
//! into its `Placeholders`.

use std::path::PathBuf;

/// The known folders of the current user. A folder this OS does not have
/// (the Windows ones on Linux and the other way round), or that the OS
/// could not tell, is `None`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct KnownFolders {
    pub home: Option<PathBuf>,
    pub win_app_data: Option<PathBuf>,
    pub win_local_app_data: Option<PathBuf>,
    pub win_local_app_data_low: Option<PathBuf>,
    pub win_documents: Option<PathBuf>,
    pub win_public: Option<PathBuf>,
    pub win_program_data: Option<PathBuf>,
    pub win_dir: Option<PathBuf>,
    pub xdg_data: Option<PathBuf>,
    pub xdg_config: Option<PathBuf>,
    /// Whether file names on this OS compare without letter case
    /// (Windows) or exactly (Linux).
    pub names_ignore_case: bool,
}

impl KnownFolders {
    /// The placeholder names of folders this OS has but that could not be
    /// found now (Documents on a drive that is not plugged in). Rules
    /// starting there must count as missed, not as "no saves".
    pub fn missing(&self) -> Vec<&'static str> {
        self.by_placeholder_name()
            .into_iter()
            .filter(|(name, dir)| dir.is_none() && self.os_has(name))
            .map(|(name, _)| name)
            .collect()
    }

    /// Whether this OS has a folder for this placeholder at all.
    fn os_has(&self, name: &str) -> bool {
        let windows_only = name.starts_with("win");
        let linux_only = name.starts_with("xdg");
        if self.names_ignore_case {
            !linux_only
        } else {
            // On Linux the XDG folders may simply not exist yet (a fresh
            // account); only home is always there.
            !windows_only && !linux_only
        }
    }
}

impl KnownFolders {
    /// Every folder with the name of the save-rule placeholder it fills
    /// (`winAppData` for `<winAppData>`). This is the one place that pairs
    /// the two; the save engine looks the names up with `Anchor::from_name`.
    pub fn by_placeholder_name(&self) -> [(&'static str, Option<&PathBuf>); 10] {
        [
            ("home", self.home.as_ref()),
            ("winAppData", self.win_app_data.as_ref()),
            ("winLocalAppData", self.win_local_app_data.as_ref()),
            ("winLocalAppDataLow", self.win_local_app_data_low.as_ref()),
            ("winDocuments", self.win_documents.as_ref()),
            ("winPublic", self.win_public.as_ref()),
            ("winProgramData", self.win_program_data.as_ref()),
            ("winDir", self.win_dir.as_ref()),
            ("xdgData", self.xdg_data.as_ref()),
            ("xdgConfig", self.xdg_config.as_ref()),
        ]
    }
}

// Not derived: the paths hold the user's name and must not reach logs.
// Shows which folders are known, not where they are.
impl std::fmt::Debug for KnownFolders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut out = f.debug_struct("KnownFolders");
        for (name, dir) in self.by_placeholder_name() {
            out.field(name, &if dir.is_some() { "known" } else { "-" });
        }
        out.field("names_ignore_case", &self.names_ignore_case)
            .finish()
    }
}

/// Asks the OS for the known folders of the current user.
pub fn known_folders() -> KnownFolders {
    os::known_folders()
}

/// Where Asobia keeps its own data for the current user: `Asobia` in
/// `%LOCALAPPDATA%` on Windows, `asobia` in `$XDG_DATA_HOME` (by default
/// `~/.local/share`) on Linux. The folder may not exist yet. `None` if the
/// OS cannot tell where the parent folder is.
///
/// Local, not roaming: the vault can be large, and Windows copies roaming
/// folders on every sign-in.
pub fn asobia_data_dir() -> Option<PathBuf> {
    os::asobia_data_dir()
}

/// One Windows known folder by its id (for the provider host).
#[cfg(windows)]
pub(crate) fn windows_known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    os::known_folder(id)
}

#[cfg(windows)]
mod os {
    use std::ffi::{OsString, c_void};
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::ptr;

    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Documents, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Profile,
        FOLDERID_ProgramData, FOLDERID_Public, FOLDERID_RoamingAppData, FOLDERID_Windows,
        SHGetKnownFolderPath,
    };
    use windows_sys::core::{GUID, PWSTR};

    use super::KnownFolders;

    pub(super) fn asobia_data_dir() -> Option<PathBuf> {
        known_folder(&FOLDERID_LocalAppData).map(|dir| dir.join("Asobia"))
    }

    pub(super) fn known_folders() -> KnownFolders {
        KnownFolders {
            home: known_folder(&FOLDERID_Profile),
            win_app_data: known_folder(&FOLDERID_RoamingAppData),
            win_local_app_data: known_folder(&FOLDERID_LocalAppData),
            win_local_app_data_low: known_folder(&FOLDERID_LocalAppDataLow),
            win_documents: known_folder(&FOLDERID_Documents),
            win_public: known_folder(&FOLDERID_Public),
            win_program_data: known_folder(&FOLDERID_ProgramData),
            win_dir: known_folder(&FOLDERID_Windows),
            xdg_data: None,
            xdg_config: None,
            names_ignore_case: true,
        }
    }

    /// One known folder, or `None` if the shell cannot tell (for example a
    /// redirected folder whose target is offline).
    pub(crate) fn known_folder(id: &GUID) -> Option<PathBuf> {
        let mut raw: PWSTR = ptr::null_mut();
        // SAFETY: `id` is a valid GUID for the whole call, a null token
        // means "the current user", flags 0 is KF_FLAG_DEFAULT, and `raw`
        // is a valid place for the result pointer.
        let result = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut raw) };
        let path = if result >= 0 && !raw.is_null() {
            // SAFETY: on success `raw` points to a NUL-terminated UTF-16
            // string owned by us until `CoTaskMemFree` below.
            Some(PathBuf::from(unsafe { from_wide_nul(raw) }))
        } else {
            None
        };
        // SAFETY: the shell allocates the string with the COM allocator and
        // asks the caller to free it, also when the call failed (then it is
        // null, which `CoTaskMemFree` accepts). `raw` is not used after.
        unsafe { CoTaskMemFree(raw as *const c_void) };
        path
    }

    /// Copies a NUL-terminated UTF-16 string.
    ///
    /// # Safety
    ///
    /// `text` must point to a readable UTF-16 string that ends with a NUL.
    unsafe fn from_wide_nul(text: *const u16) -> OsString {
        let mut len = 0;
        // SAFETY: the caller promises a NUL before the end of the string,
        // so every index up to and including it is readable.
        while unsafe { *text.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: the `len` units before the NUL were just read above.
        OsString::from_wide(unsafe { std::slice::from_raw_parts(text, len) })
    }
}

#[cfg(not(windows))]
mod os {
    use std::env;
    use std::path::{Path, PathBuf};

    use super::KnownFolders;

    pub(super) fn known_folders() -> KnownFolders {
        let home = env::home_dir().filter(|h| h.is_absolute());
        KnownFolders {
            xdg_data: xdg_folder("XDG_DATA_HOME", home.as_deref(), ".local/share"),
            xdg_config: xdg_folder("XDG_CONFIG_HOME", home.as_deref(), ".config"),
            home,
            names_ignore_case: false,
            ..KnownFolders::default()
        }
    }

    /// Unlike `xdg_folder` below, the default folder counts even if it does
    /// not exist yet: Asobia creates it.
    pub(super) fn asobia_data_dir() -> Option<PathBuf> {
        let base = match env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
            Some(dir) if dir.is_absolute() => dir,
            _ => env::home_dir()
                .filter(|h| h.is_absolute())?
                .join(".local/share"),
        };
        Some(base.join("asobia"))
    }

    /// An XDG base folder: the variable if it holds an absolute path (the
    /// XDG spec says to ignore relative ones), else the default under home
    /// if it exists. A default folder that does not exist yet is `None`:
    /// nothing has been saved there, which is not a missing drive.
    fn xdg_folder(var: &str, home: Option<&Path>, default: &str) -> Option<PathBuf> {
        match env::var_os(var).map(PathBuf::from) {
            Some(dir) if dir.is_absolute() => Some(dir),
            _ => home.map(|h| h.join(default)).filter(|dir| dir.is_dir()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_computer_has_a_home_and_every_known_folder_is_absolute() {
        let folders = known_folders();
        assert!(folders.home.is_some());
        for (name, dir) in folders.by_placeholder_name() {
            assert!(
                dir.is_none_or(|d| d.is_absolute()),
                "{name} is not absolute"
            );
        }
        assert!(folders.missing().is_empty(), "{:?}", folders.missing());
        if cfg!(windows) {
            assert!(folders.names_ignore_case);
            assert!(folders.win_app_data.is_some() && folders.win_documents.is_some());
            assert!(folders.xdg_data.is_none());
        } else {
            assert!(!folders.names_ignore_case);
            assert!(folders.win_app_data.is_none());
        }
    }

    #[test]
    fn the_asobia_data_folder_is_absolute_and_named_after_asobia() {
        let dir = asobia_data_dir().unwrap_or_default();
        assert!(dir.is_absolute());
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        assert_eq!(name.to_lowercase(), "asobia");
    }

    #[test]
    fn a_windows_folder_that_cannot_be_found_is_missing() {
        let folders = KnownFolders {
            home: Some(PathBuf::from("/x")),
            names_ignore_case: true,
            ..KnownFolders::default()
        };
        assert!(folders.missing().contains(&"winDocuments"));
        assert!(!folders.missing().contains(&"xdgData"));
        let linux = KnownFolders {
            names_ignore_case: false,
            ..KnownFolders::default()
        };
        assert_eq!(linux.missing(), ["home"]);
    }

    #[test]
    fn debug_hides_the_paths() {
        let folders = known_folders();
        let shown = format!("{folders:?}");
        let home = folders.home.unwrap_or_default();
        assert!(!shown.contains(&*home.to_string_lossy()));
    }
}
