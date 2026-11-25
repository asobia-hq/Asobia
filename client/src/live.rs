//! The live mode for working on the look (feature `qml-live`, `scripts/live.ps1`): the window
//! loads its QML from the source folder and is made anew about a second after a QML file
//! changes. The work is in `cpp/live_reload.cpp`; this only hands it the folders.
//!
//! - `ASOBIA_QML_LIVE`: the `client` folder of the sources.
//! - `ASOBIA_QML_LIVE_MIRROR`: a scratch folder for the modules laid out on disk.

use std::ffi::{CString, c_char, c_void};
use std::pin::Pin;

use cxx_qt_lib::QQmlApplicationEngine;

unsafe extern "C" {
    /// `cpp/live_reload.cpp`.
    fn asobia_live_start(engine: *mut c_void, source: *const c_char, mirror: *const c_char)
    -> bool;
}

/// `None` when the live mode is not asked for (the window loads as usual); else whether it
/// started, with the window loaded. When it did not, there is no window.
pub fn start(engine: Pin<&mut QQmlApplicationEngine>) -> Option<bool> {
    let source = std::env::var("ASOBIA_QML_LIVE")
        .ok()
        .filter(|s| !s.is_empty())?;
    let mirror = std::env::var("ASOBIA_QML_LIVE_MIRROR").unwrap_or_default();
    let (Ok(source), Ok(mirror)) = (CString::new(source), CString::new(mirror)) else {
        return Some(false);
    };
    if mirror.is_empty() {
        crate::log("ASOBIA_QML_LIVE_MIRROR is not set");
        return Some(false);
    }
    // SAFETY: the engine is a live C++ QQmlApplicationEngine that outlives the live mode (main
    // drops it only after the event loop); it is not moved, only its address is passed. Both
    // strings are NUL-terminated and outlive the call.
    let started = unsafe {
        let engine = std::ptr::from_mut(engine.get_unchecked_mut()).cast::<c_void>();
        asobia_live_start(engine, source.as_ptr(), mirror.as_ptr())
    };
    Some(started)
}
