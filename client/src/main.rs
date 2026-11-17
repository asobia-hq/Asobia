//! The Asobia window. See the README next to this crate for building and running it.
//!
//! Start-up: Qt application, translation, QML engine with `Main.qml` (module `Asobia.App`).
//! QML creates the one Rust object, `Backend` (`backend.rs`), which connects to the daemon
//! on a background thread (`daemon_link.rs`; today the in-process `fake_daemon.rs`).
//!
//! Environment:
//! - `ASOBIA_LANG`: language of the window (`ru`, `en`); default the system language.
//! - `ASOBIA_SMOKE=1`: run the headless smoke test (`qml/Smoke.qml`) and exit with its result.
//! - `ASOBIA_LOG`: also append the log lines to this file.
//! - `ASOBIA_WINDOW=WxH`, `ASOBIA_THEME=light`: start size and theme.

mod backend;
mod daemon_link;
mod fake_daemon;
mod library_rows;
mod scheme;

use std::ffi::CString;
use std::io::Write;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QUrl};

// The design system's QML module lives in its own crate; nothing in Rust uses it, so this line
// makes the linker keep it (see the cxx-qt book, "Common issues").
extern crate asobia_ui_kit;

unsafe extern "C" {
    /// `cpp/translations.cpp`.
    fn asobia_install_translator(lang: *const std::ffi::c_char) -> bool;
}

const MAIN_QML: &str = "qrc:/qt/qml/Asobia/App/qml/Main.qml";

static START: OnceLock<Instant> = OnceLock::new();
static LOG_FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

/// One line to stderr and, if `ASOBIA_LOG` is set, to that file, prefixed with the
/// milliseconds since start. Never write absolute paths or user names here.
pub fn log(message: &str) {
    let ms = START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3;
    let line = format!("[{ms:>9.1} ms] {message}\n");
    eprint!("{line}");
    let file = LOG_FILE.get_or_init(|| {
        let path = std::env::var_os("ASOBIA_LOG")?;
        let file = std::fs::File::options()
            .create(true)
            .append(true)
            .open(path)
            .ok()?;
        Some(Mutex::new(file))
    });
    if let Some(file) = file
        && let Ok(mut file) = file.lock()
    {
        let _ = file.write_all(line.as_bytes());
    }
}

fn install_translator() {
    let lang = std::env::var("ASOBIA_LANG").unwrap_or_default();
    let lang = CString::new(lang).unwrap_or_default();
    // SAFETY: a NUL-terminated string that outlives the call; the application exists.
    if !unsafe { asobia_install_translator(lang.as_ptr()) } {
        log("no translation could be loaded; the window shows string ids");
    }
}

fn main() {
    START.get_or_init(Instant::now);
    let mut app = QGuiApplication::new();
    install_translator();
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from(MAIN_QML));
    }
    let code = match app.as_mut() {
        Some(app) => app.exec(),
        None => 2,
    };
    log(&format!("exit code {code}"));
    // Tear Qt down in order, engine before application, before process::exit skips the
    // destructors (otherwise Qt warns about thread storage at exit; spike S1).
    drop(engine);
    drop(app);
    std::process::exit(code);
}
