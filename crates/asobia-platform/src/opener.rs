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
//! | OS | How |
//! |---|---|
//! | Windows | `ShellExecuteExW` with the verb `open`, no error dialogs (`SEE_MASK_FLAG_NO_UI`), on a thread with COM set up as the call asks |
//! | Linux | `xdg-open <link>` in the background (not waited for) |
//! | macOS | `open <link>` in the background |

use std::io;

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
}

/// The system's handler of the link's scheme.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, link: &StoreLink) -> io::Result<()> {
        os::open(link.as_str())
    }
}

#[cfg(windows)]
mod os {
    use std::io;
    use std::ptr;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
    };

    /// `SW_SHOWNORMAL`: the store's window opens as it usually does.
    const SHOW_NORMAL: i32 = 1;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn open(link: &str) -> io::Result<()> {
        let verb = wide("open");
        let file = wide(link);
        // ShellExecuteEx may hand the link to a shell extension over COM:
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
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: verb.as_ptr(),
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
    use std::ffi::OsString;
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

    pub(super) fn open(link: &str) -> io::Result<()> {
        let program = OPENERS
            .iter()
            .map(Path::new)
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        crate::background::spawn_background(program, &[OsString::from(link)], None).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
