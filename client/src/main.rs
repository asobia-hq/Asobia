//! The Asobia window. See the README next to this crate for building and running it.
//!
//! Start-up: Qt application, translation, QML engine with `Main.qml` (module `Asobia.App`).
//! QML creates the one Rust object, `Backend` (`backend.rs`), which connects to the daemon
//! on a background thread (`daemon_link.rs`: the real daemon over the local channel, started
//! when it does not run; the in-process `fake_daemon.rs` for the smoke test).
//!
//! Environment:
//! - `ASOBIA_LANG`: language of the window (`ru`, `en`); default the system language. The
//!   language setting (settings page) switches it live; its "System" means this variable.
//! - `ASOBIA_SMOKE=1`: run the headless smoke test (`qml/Smoke.qml`) and exit with its result.
//! - `ASOBIA_LOG`: also append the log lines to this file.
//! - `ASOBIA_WINDOW=WxH`: start size. `ASOBIA_THEME=light|dark`: what the theme setting's
//!   "System" means (default: the system's light or dark).
//! - `ASOBIA_FRAME=system`: keep the system title bar (Windows; elsewhere it always stays).
//! - `ASOBIA_LOOK_CACHE=<file>`: where the window keeps its last appearance (`look_cache.rs`).
//! - `ASOBIA_FEATHER=1`: the Feather mode (no trailers); not a setting before release.
//! - `ASOBIA_DAEMON=fake|real`, `ASOBIA_CHANNEL=<name>`: which daemon, on which channel (see
//!   `daemon_link.rs`).

mod backend;
mod cover_seed;
mod daemon_link;
mod fake_daemon;
mod library_rows;
mod look_cache;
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
    /// `cpp/app_support.cpp`.
    fn asobia_window_count() -> std::ffi::c_int;
    /// `cpp/app_support.cpp`.
    fn asobia_set_window_icon();
}

/// The exit code when `Main.qml` could not be loaded.
const EXIT_QML_FAILED: i32 = 3;

const MAIN_QML: &str = "qrc:/qt/qml/Asobia/App/qml/Main.qml";

static START: OnceLock<Instant> = OnceLock::new();
static LOG_FILE: OnceLock<Option<Mutex<std::fs::File>>> = OnceLock::new();

/// Text from outside (the daemon, QML) made safe to show or log: control characters
/// (line breaks included) become spaces, and at most `max_chars` characters are kept.
pub fn plain_text(text: &str, max_chars: usize) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max_chars)
        .collect()
}

/// One line to stderr and, if `ASOBIA_LOG` is set, to that file, prefixed with the
/// milliseconds since start. The message is made one plain line (`plain_text`), so text
/// that reached it from outside cannot forge log lines. Never log absolute paths or user
/// names, nor the display text of errors (it may quote daemon data): log error kinds.
pub fn log(message: &str) {
    let ms = START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1e3;
    let message = plain_text(message, 500);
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

static START_LANGUAGE: OnceLock<String> = OnceLock::new();

/// The language the window starts in: `ASOBIA_LANG`, else the language the window showed
/// last time (`look_cache`), else "" (the system's).
pub fn start_language() -> &'static str {
    START_LANGUAGE.get_or_init(|| {
        let env = std::env::var("ASOBIA_LANG").unwrap_or_default();
        if !env.is_empty() {
            return env;
        }
        look_cache::read()
            .get("ui.language")
            .and_then(serde_json::Value::as_str)
            .filter(|lang| matches!(*lang, "en" | "ru"))
            .unwrap_or_default()
            .to_owned()
    })
}

fn install_translator() {
    let lang = CString::new(start_language()).unwrap_or_default();
    // SAFETY: a NUL-terminated string that outlives the call; the application exists.
    if !unsafe { asobia_install_translator(lang.as_ptr()) } {
        log("no translation could be loaded; the window shows string ids");
    }
}

/// The protocols Qt's FFmpeg backend may open for trailers: local files only. The window opens
/// no network connection (red team H1, 22.11.2026: FFmpeg's https checks no certificate, and a
/// playlist could lead it to any host); the daemon downloads trailers through its network
/// module into its media cache (`docs/spec/ipc.md`, "Trailers"). Qt passes this list to FFmpeg
/// as `protocol_whitelist`, also for the files a local playlist names.
const FFMPEG_PROTOCOLS: &str = "file";

fn main() {
    START.get_or_init(Instant::now);
    // Always ours, whatever the environment held: a wider list from outside would let FFmpeg
    // back onto the network.
    // SAFETY: the first thing main does, before Qt or any other thread starts, so nothing
    // reads the environment concurrently.
    unsafe { std::env::set_var("QT_FFMPEG_PROTOCOL_WHITELIST", FFMPEG_PROTOCOLS) };
    let mut app = QGuiApplication::new();
    install_translator();
    // SAFETY: a plain Qt call on the GUI thread, after the application exists.
    unsafe { asobia_set_window_icon() };
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from(MAIN_QML));
    }
    // SAFETY: a plain Qt query on the GUI thread, after the application exists.
    let loaded = unsafe { asobia_window_count() } > 0;
    let code = match app.as_mut() {
        Some(app) if loaded => app.exec(),
        Some(_) => {
            log("the window could not be loaded (Main.qml); see the Qt messages above");
            EXIT_QML_FAILED
        }
        None => 2,
    };
    log(&format!("exit code {code}"));
    // Tear Qt down in order, engine before application, before process::exit skips the
    // destructors (otherwise Qt warns about thread storage at exit; spike S1).
    drop(engine);
    drop(app);
    std::process::exit(code);
}
