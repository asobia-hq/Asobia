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
//! - `ASOBIA_SYNC_RESIZE=1`: during a live resize every size step is rendered and presented
//!   before the window procedure returns (one mouse step, one frame; `cpp/window_frame.cpp`).
//! - `ASOBIA_RESIZE_TRACE=1`: one log line per presented frame while a live resize runs (the
//!   milliseconds since the last line, the window's size).
//! - `ASOBIA_LOOK_CACHE=<file>`: where the window keeps its last appearance (`look_cache.rs`).
//! - `ASOBIA_CARD_LOOKS=<file>`: where it keeps the looks of drawn cards (`card_art/looks.rs`).
//! - `ASOBIA_FEATHER=1`: the Feather mode (no trailers); not a setting before release.
//! - `ASOBIA_DAEMON=fake|real`, `ASOBIA_CHANNEL=<name>`: which daemon, on which channel (see
//!   `daemon_link.rs`).
//! - `ASOBIA_QML_LIVE`, `ASOBIA_QML_LIVE_MIRROR`: the live mode, only in a build with the
//!   feature `qml-live` (`live.rs`, `scripts/live.ps1`).

mod add_game;
mod backend;
mod card_art;
mod cover_seed;
mod daemon_link;
mod epic_link;
mod fake_add;
mod fake_daemon;
mod fake_epic;
mod fake_install;
mod fake_launch;
mod fake_media;
mod fake_saves;
mod fake_stream;
mod fake_tabs;
mod hero_shade;
mod install_link;
mod jobs_cache;
mod launch_link;
mod library_rows;
#[cfg(feature = "qml-live")]
mod live;
mod look_cache;
mod saves_link;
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
    /// `cpp/app_support.cpp`: `qputenv`, into the C runtime's environment Qt reads.
    fn asobia_set_qt_env(name: *const std::ffi::c_char, value: *const std::ffi::c_char) -> bool;
    /// `cpp/app_support.cpp`: `qgetenv` into a buffer; the length, or -1.
    fn asobia_qt_env(
        name: *const std::ffi::c_char,
        out: *mut std::ffi::c_char,
        size: std::ffi::c_int,
    ) -> std::ffi::c_int;
}

/// Sets an environment variable for Qt (see `asobia_set_qt_env`).
fn set_qt_env(name: &str, value: &str) -> bool {
    let (Ok(name), Ok(value)) = (CString::new(name), CString::new(value)) else {
        return false;
    };
    // SAFETY: two NUL-terminated strings that outlive the call.
    unsafe { asobia_set_qt_env(name.as_ptr(), value.as_ptr()) }
}

/// An environment variable as Qt reads it (the C runtime's copy), `None` when it is unset.
fn qt_env(name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;
    let mut buffer = vec![0 as std::ffi::c_char; 1024];
    let size = std::ffi::c_int::try_from(buffer.len()).ok()?;
    // SAFETY: a NUL-terminated name and a buffer of `size` bytes, both alive for the call.
    let n = unsafe { asobia_qt_env(name.as_ptr(), buffer.as_mut_ptr(), size) };
    let n = usize::try_from(n).ok()?;
    let bytes: Vec<u8> = buffer.iter().take(n).map(|&c| c as u8).collect();
    String::from_utf8(bytes).ok()
}

/// Limits Qt's FFmpeg to [`FFMPEG_PROTOCOLS`], whatever the environment held, and checks
/// that Qt sees it. Through the C runtime, where Qt reads it (red team 22.11.2026: Rust's
/// `std::env::set_var` never reached Qt, so a parent's wider list won).
/// Also pins Qt Multimedia to its FFmpeg backend (`QT_MEDIA_BACKEND`), the one that honours
/// the list: a parent's `windows` would pick Media Foundation, which knows no such limit (red
/// team M6).
fn limit_ffmpeg_protocols() -> bool {
    set_qt_env(MEDIA_BACKEND_ENV, MEDIA_BACKEND)
        && qt_env(MEDIA_BACKEND_ENV).as_deref() == Some(MEDIA_BACKEND)
        && set_qt_env(FFMPEG_ENV, FFMPEG_PROTOCOLS)
        && qt_env(FFMPEG_ENV).as_deref() == Some(FFMPEG_PROTOCOLS)
}

/// The variable that picks Qt Multimedia's backend, and the one the window uses.
const MEDIA_BACKEND_ENV: &str = "QT_MEDIA_BACKEND";
const MEDIA_BACKEND: &str = "ffmpeg";

/// The variable Qt's D3D11 renderer reads to drop the flip-model swapchain (`src/gui/rhi/`
/// in Qt, `QT_D3D_NO_FLIP`).
const D3D_NO_FLIP_ENV: &str = "QT_D3D_NO_FLIP";

/// Asks Qt's D3D11 renderer for the legacy swapchain instead of the flip-model one, unless the
/// environment already carries `QT_D3D_NO_FLIP` (the user's value, also "0", then wins). The
/// flip model presents a new window size 1-3 frames after Windows has moved the frame: during a
/// live resize the strips the move uncovers keep the old picture until then, painted by the
/// `WM_ERASEBKGND` brush (`cpp/window_frame.cpp`). The legacy swapchain resizes at once;
/// measured on the test machine (165 Hz): the resize steps that lagged fell from 77 % to 12 %,
/// and the main-thread block per step from 5.4 to 2.6 ms. Before the application starts,
/// through the C runtime (see [`limit_ffmpeg_protocols`]), which is where Qt reads it.
fn prefer_no_flip_swapchain() {
    if qt_env(D3D_NO_FLIP_ENV).is_some() {
        return; // the user set the variable: their value wins
    }
    if !set_qt_env(D3D_NO_FLIP_ENV, "1") {
        // Not expected (only out of memory fails): a live resize then lags a frame or two
        // behind the window frame, as before this workaround.
        log("QT_D3D_NO_FLIP could not be set; live resizes will lag");
    }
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

/// The window's own languages: the codes the language setting stores (`ui.language`, besides
/// "system"), which are also the names of `i18n/asobia_<code>.ts`. "pseudo" is the smoke
/// test's accented test language (`build.rs`), not a choice for people.
pub const LANGUAGES: [&str; 10] = [
    "en", "ru", "zh_CN", "es", "pt_BR", "de", "fr", "ja", "ko", "pseudo",
];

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
            .filter(|lang| LANGUAGES.contains(lang))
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

/// The variable Qt's FFmpeg backend reads the list from.
const FFMPEG_ENV: &str = "QT_FFMPEG_PROTOCOL_WHITELIST";

/// Loads `Main.qml`: from the exe, or in the live mode from the sources (`live.rs`).
fn load_window(engine: std::pin::Pin<&mut QQmlApplicationEngine>) {
    #[cfg(feature = "qml-live")]
    let mut engine = engine;
    #[cfg(feature = "qml-live")]
    if let Some(started) = live::start(engine.as_mut()) {
        if !started {
            log("the live mode did not start; see the lines above");
        }
        return;
    }
    engine.load(&QUrl::from(MAIN_QML));
}

fn main() {
    START.get_or_init(Instant::now);
    // Always ours, whatever the environment held: a wider list from outside would let FFmpeg
    // back onto the network. Before Qt starts, so its media plugin reads only this.
    if !limit_ffmpeg_protocols() {
        // Not expected (only out of memory fails); FFmpeg's own default for a local file
        // (file, crypto, data) still opens no network.
        log("the FFmpeg protocol list could not be set");
    }
    prefer_no_flip_swapchain();
    let mut app = QGuiApplication::new();
    install_translator();
    // SAFETY: a plain Qt call on the GUI thread, after the application exists.
    unsafe { asobia_set_window_icon() };
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        card_art::install(engine.as_mut());
        load_window(engine);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Red team (22.11.2026): `std::env::set_var` changes the process block, which Qt does
    /// not read. What counts is what the C runtime gives Qt, so the test reads it there.
    #[test]
    fn qt_sees_only_file_for_ffmpeg_whatever_the_parent_set() {
        // A parent's wider list, where Qt would read it.
        assert!(set_qt_env(FFMPEG_ENV, "file,http,https,tcp,tls"));
        assert!(set_qt_env(MEDIA_BACKEND_ENV, "windows"));
        assert_eq!(
            qt_env(FFMPEG_ENV).as_deref(),
            Some("file,http,https,tcp,tls")
        );
        assert!(limit_ffmpeg_protocols());
        assert_eq!(qt_env(FFMPEG_ENV).as_deref(), Some("file"));
        assert_eq!(qt_env(MEDIA_BACKEND_ENV).as_deref(), Some("ffmpeg"));
        // Rust's own block is another thing: changing it changes nothing for Qt.
        // SAFETY: nothing else in this test binary reads this variable.
        unsafe { std::env::set_var(FFMPEG_ENV, "file,https") };
        assert_eq!(qt_env(FFMPEG_ENV).as_deref(), Some("file"));
        assert_eq!(qt_env("ASOBIA_NO_SUCH_VARIABLE_HERE"), None);
    }

    /// The user's `QT_D3D_NO_FLIP` wins: whatever it says, the window does not change it (the
    /// legacy swapchain is asked for only while the variable is unset).
    #[test]
    fn qt_keeps_the_users_d3d_no_flip() {
        assert!(set_qt_env(D3D_NO_FLIP_ENV, "0"));
        prefer_no_flip_swapchain();
        assert_eq!(qt_env(D3D_NO_FLIP_ENV).as_deref(), Some("0"));
    }
}
