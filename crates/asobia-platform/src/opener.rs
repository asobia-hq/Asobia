//! Opening a store's link with the program the system has for it:
//! `steam://install/<appid>` starts Steam (if it does not run) and shows
//! its install dialog.
//!
//! Only links made by [`StoreLink`] can be opened, and [`StoreLink`] makes
//! only the few that Asobia needs, from a strict id: never a path, a web
//! address or text from a store file. The daemon holds an
//! `Arc<dyn Opener>`: [`SystemOpener`] for real, a fake in tests, which
//! must never start a store.
//!
//! The same trait opens a folder in the system's file manager
//! ([`Opener::open_folder`]), given as a path, never as text that is run: no
//! command line is built from it.
//!
//! | OS | How |
//! |---|---|
//! | Windows | `ShellExecuteExW` with the verb `open`, no error dialogs (`SEE_MASK_FLAG_NO_UI`), on a thread with COM set up as the call asks; a folder with the class fixed to `Folder` (`SEE_MASK_CLASSNAME`), so a program swapped in for it is never run |
//! | Linux | `xdg-open <link>` in the background (not waited for) |
//! | macOS | `open <link>` in the background |

use std::ffi::OsStr;
use std::io;
use std::path::Path;

/// A link to a store's own action, made only here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreLink(String);

impl StoreLink {
    /// `steam://install/<appid>` for a strict Steam app id: ASCII digits
    /// only, no sign, no leading zero, not 0, at most 10 digits (it fits a
    /// `u32`). Anything else (`10 -shutdown`, `+10`, `010`) is `None`.
    pub fn steam_install(appid: &str) -> Option<StoreLink> {
        let strict = !appid.is_empty()
            && appid.len() <= 10
            && appid.bytes().all(|b| b.is_ascii_digit())
            && !appid.starts_with('0')
            && appid.parse::<u32>().is_ok();
        strict.then(|| StoreLink(format!("steam://install/{appid}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Opens store links. Implementations must not block for long: the call
/// returns once the system took the link.
pub trait Opener: Send + Sync {
    fn open(&self, link: &StoreLink) -> io::Result<()>;

    /// Shows `folder` in the system's file manager. The caller has checked it is a
    /// plain folder. The default says no, so a fake that only takes links opens no
    /// folder by accident.
    fn open_folder(&self, _folder: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// The system's handler of the link's scheme.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, link: &StoreLink) -> io::Result<()> {
        os::open(OsStr::new(link.as_str()))
    }

    fn open_folder(&self, folder: &Path) -> io::Result<()> {
        os::open_folder(folder.as_os_str())
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt as _;
    use std::ptr;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };

    /// `SW_SHOWNORMAL`: the store's window opens as it usually does.
    const SHOW_NORMAL: i32 = 1;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The Shell's own class of folders (`HKCR\Folder`): with it a name is only ever
    /// shown as a folder, never run, whatever it ends in.
    pub(super) const FOLDER_CLASS: &str = "Folder";

    pub(super) fn open(target: &OsStr) -> io::Result<()> {
        execute(target, None)
    }

    /// Shows a folder and nothing else: the class is fixed to `Folder`, so if the path
    /// was swapped for a program after it was checked, the Shell does not run it.
    pub(super) fn open_folder(target: &OsStr) -> io::Result<()> {
        execute(target, Some(FOLDER_CLASS))
    }

    fn execute(target: &OsStr, class: Option<&str>) -> io::Result<()> {
        let verb = wide("open");
        let class_name = class.map(wide);
        // A NUL inside would cut the name short: refused, never opened.
        if target.encode_wide().any(|unit| unit == 0) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let file: Vec<u16> = target.encode_wide().chain(std::iter::once(0)).collect();
        // ShellExecuteEx may hand the link or folder to a shell extension over COM:
        // the thread needs COM, single-threaded, as its documentation says.
        // SAFETY: plain call; a success (S_OK or S_FALSE) is paired with
        // CoUninitialize below, a failure is not.
        let com = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // Wait until the link is handed over (the thread may end right
            // after), and never show an error dialog from the daemon.
            fMask: SEE_MASK_NOASYNC
                | SEE_MASK_FLAG_NO_UI
                | if class_name.is_some() {
                    SEE_MASK_CLASSNAME
                } else {
                    0
                },
            lpVerb: verb.as_ptr(),
            lpClass: class_name.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
            lpFile: file.as_ptr(),
            nShow: SHOW_NORMAL,
            ..Default::default()
        };
        // SAFETY: `info` is a valid SHELLEXECUTEINFOW of the right size whose
        // strings are NUL-terminated and outlive the call.
        let ok = unsafe { ShellExecuteExW(&mut info) } != 0;
        let error = io::Error::last_os_error();
        if com >= 0 {
            // SAFETY: pairs the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        if ok { Ok(()) } else { Err(error) }
    }
}

#[cfg(not(windows))]
mod os {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::path::Path;

    /// The system's opener of links, at its usual place.
    #[cfg(target_os = "macos")]
    const OPENERS: &[&str] = &["/usr/bin/open"];
    #[cfg(not(target_os = "macos"))]
    const OPENERS: &[&str] = &[
        "/usr/bin/xdg-open",
        "/usr/local/bin/xdg-open",
        "/bin/xdg-open",
    ];

    pub(super) fn open_folder(target: &OsStr) -> io::Result<()> {
        open(target)
    }

    pub(super) fn open(target: &OsStr) -> io::Result<()> {
        let program = OPENERS
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        crate::background::spawn_background(program, &[OsString::from(target)], None).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder never goes the way a link goes: the folder function is its own, and a
    /// fake opener that only takes links opens no folder.
    #[test]
    fn a_folder_has_its_own_opening_and_a_link_only_fake_refuses_it() {
        struct LinksOnly;
        impl Opener for LinksOnly {
            fn open(&self, _link: &StoreLink) -> io::Result<()> {
                Ok(())
            }
        }
        let refused = LinksOnly.open_folder(Path::new("/games/demo")).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported);
    }

    #[cfg(windows)]
    #[test]
    fn the_windows_folder_function_fixes_the_shell_class() {
        // Not called against the real Shell: only that the class is the folder class.
        assert_eq!(os::FOLDER_CLASS, "Folder");
    }

    #[test]
    fn only_strict_steam_ids_make_a_link() {
        assert_eq!(
            StoreLink::steam_install("1245620").map(|l| l.0),
            Some("steam://install/1245620".to_owned())
        );
        assert!(StoreLink::steam_install("4294967295").is_some());
        for bad in [
            "",
            "0",
            "010",
            "+10",
            "-10",
            "10 -shutdown",
            "10/../uninstall/10",
            "4294967296",
            "99999999999",
            "１０",
            "10\0",
        ] {
            assert_eq!(StoreLink::steam_install(bad), None, "{bad:?}");
        }
    }
}
