//! The system's "open file" dialog, for the window's + button: one game
//! program or shortcut (`.exe`, `.lnk`).
//!
//! | OS | How |
//! |---|---|
//! | Windows | `GetOpenFileNameW`: without hooks or templates it shows the system's modern file dialog (the Common Item Dialog), the same one Qt's own file dialog uses; shortcuts are returned as themselves, not followed |
//! | elsewhere | not built yet: [`PickError::Unsupported`] |
//!
//! The dialog is modal to the window it is given and blocks the calling
//! thread until the user picks or cancels, so the window calls it on a
//! thread of its own (the window keeps drawing meanwhile). Nothing is
//! opened: the path picked is only returned.

use std::path::PathBuf;

/// The words of the dialog, in the window's language.
#[derive(Debug, Clone, Default)]
pub struct PickTexts {
    /// The dialog's title ("Add a game").
    pub title: String,
    /// The filter's name ("Games and shortcuts").
    pub filter: String,
}

/// The window the dialog belongs to (it stays above it, and the window
/// takes no input meanwhile). Taken on the window's own thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Owner(isize);

impl Owner {
    /// The active window of the calling thread (the window, when its own
    /// thread asks just after a click on it); none when it has none.
    pub fn active() -> Self {
        Self(os::active_window())
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PickError {
    #[error("this system has no file dialog Asobia can open yet")]
    Unsupported,
    /// The dialog could not be shown (the system's error code).
    #[error("the file dialog failed (code {0})")]
    Failed(u32),
}

/// Shows the dialog and waits for the user: the path picked, or `None`
/// when they cancelled.
pub fn pick_game_file(owner: Owner, texts: &PickTexts) -> Result<Option<PathBuf>, PickError> {
    os::pick(owner.0, texts)
}

#[cfg(windows)]
mod os {
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::ptr;

    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER,
        OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_NODEREFERENCELINKS,
        OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;

    use super::{PickError, PickTexts};

    /// Room for the longest path Windows gives (long paths included).
    const PATH_UNITS: usize = 32 * 1024;

    pub(super) fn active_window() -> isize {
        // SAFETY: a plain query of the calling thread's state.
        unsafe { GetActiveWindow() as isize }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16()
            .filter(|&u| u != 0)
            .chain(std::iter::once(0))
            .collect()
    }

    pub(super) fn pick(owner: isize, texts: &PickTexts) -> Result<Option<PathBuf>, PickError> {
        // "<name> (*.exe, *.lnk)\0*.exe;*.lnk\0\0": pairs of a name and its patterns.
        let mut filter: Vec<u16> = Vec::new();
        for part in [
            format!("{} (*.exe, *.lnk)", texts.filter),
            "*.exe;*.lnk".into(),
        ] {
            filter.extend(wide(&part));
        }
        filter.push(0);
        let title = wide(&texts.title);
        let mut file = vec![0u16; PATH_UNITS];
        let mut ofn = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner as _,
            lpstrFilter: filter.as_ptr(),
            nFilterIndex: 1,
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: PATH_UNITS as u32,
            lpstrTitle: if texts.title.is_empty() {
                ptr::null()
            } else {
                title.as_ptr()
            },
            Flags: OFN_EXPLORER
                | OFN_FILEMUSTEXIST
                | OFN_PATHMUSTEXIST
                | OFN_HIDEREADONLY
                | OFN_NOCHANGEDIR
                | OFN_DONTADDTORECENT
                // A shortcut picked is returned as itself: the daemon reads
                // it under its own rules.
                | OFN_NODEREFERENCELINKS,
            ..Default::default()
        };
        // The dialog is a COM client: the thread needs COM, single-threaded.
        // SAFETY: plain call; a success (S_OK or S_FALSE) is paired with
        // CoUninitialize below, a failure is not.
        let com = unsafe {
            CoInitializeEx(
                ptr::null(),
                (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
            )
        };
        // SAFETY: `ofn` is a valid OPENFILENAMEW of the right size; its
        // strings are NUL-terminated (the filter twice at its end) and, like
        // the path buffer of `nMaxFile` units, outlive the call.
        let picked = unsafe { GetOpenFileNameW(&mut ofn) } != 0;
        // SAFETY: a plain query of the dialog's last error on this thread.
        let error = if picked {
            0
        } else {
            unsafe { CommDlgExtendedError() }
        };
        if com >= 0 {
            // SAFETY: pairs the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        if !picked {
            // 0: the user cancelled.
            return match error {
                0 => Ok(None),
                code => Err(PickError::Failed(code)),
            };
        }
        let len = file.iter().position(|&u| u == 0).unwrap_or(file.len());
        Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(
            &file[..len],
        ))))
    }
}

#[cfg(not(windows))]
mod os {
    use std::path::PathBuf;

    use super::{PickError, PickTexts};

    pub(super) fn active_window() -> isize {
        0
    }

    pub(super) fn pick(_owner: isize, _texts: &PickTexts) -> Result<Option<PathBuf>, PickError> {
        Err(PickError::Unsupported)
    }
}
