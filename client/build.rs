//! Builds the QML module `Asobia.App` (the window's pages and parts), the Rust `Backend`
//! object, the C++ `WindowFrame`, the translations and the app icon.
//!
//! Qt is found through `QMAKE` (or `qmake` in `PATH`); `scripts/env.ps1` sets it. The
//! translations are compiled with Qt's `lrelease`, found next to that `qmake`. `lrelease` is a
//! build tool: it runs here and is not shipped.

use std::path::{Path, PathBuf};
use std::process::Command;

use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

/// The app's QML files. Pages and parts live in subfolders and `import Asobia.App` to see each
/// other.
const QML_FILES: &[&str] = &[
    "qml/Main.qml",
    "qml/Smoke.qml",
    "qml/TextAudit.qml",
    "qml/VideoBench.qml",
    "qml/CoverBench.qml",
    "qml/SmokeCovers.qml",
    "qml/pages/Library.qml",
    "qml/pages/Game.qml",
    "qml/pages/Settings.qml",
    "qml/pages/Saves.qml",
    "qml/parts/SettingsState.qml",
    "qml/parts/SettingsNav.qml",
    "qml/parts/SettingsEntry.qml",
    "qml/parts/SeedSwatches.qml",
    "qml/parts/ColourPicker.qml",
    "qml/parts/LanguageSheet.qml",
    "qml/parts/EpicAccounts.qml",
    "qml/parts/EpicCard.qml",
    "qml/parts/DriveCard.qml",
    "qml/parts/InstallDialog.qml",
    "qml/SmokeInstallDialog.qml",
    "qml/SmokeSettings.qml",
    "qml/SmokeOverlay.qml",
    "qml/parts/GameCard.qml",
    "qml/parts/GridScrollBar.qml",
    "qml/parts/FilterSheet.qml",
    "qml/parts/LaunchSheet.qml",
    "qml/parts/GameMenu.qml",
    "qml/parts/DownloadBar.qml",
    "qml/parts/Downloads.qml",
    "qml/parts/WindowControls.qml",
    "qml/parts/AddGame.qml",
    "qml/SmokeAddGame.qml",
    "qml/SmokeInstalls.qml",
    "qml/SmokeInstallUi.qml",
    "qml/SmokeInstallKit.qml",
    "qml/SmokeDownloads.qml",
    "qml/SmokeSaves.qml",
    "qml/parts/SaveCopies.qml",
    "qml/parts/CopyList.qml",
    "qml/parts/SavePlaces.qml",
    "qml/parts/TabNote.qml",
    "qml/parts/GameTabs.qml",
    "qml/parts/GameAbout.qml",
    "qml/parts/GameHistory.qml",
    "qml/parts/GameSaves.qml",
    "qml/parts/MediaPictures.qml",
    "qml/parts/ShotTile.qml",
    "qml/parts/GameShots.qml",
    "qml/parts/MediaViewer.qml",
    "qml/parts/MovieFollower.qml",
    "qml/parts/TrailerPlayer.qml",
    "qml/parts/TrailerView.qml",
    "qml/SmokeTabs.qml",
];

/// One `.ts` file per language; each becomes `asobia_<lang>.qm` under `:/i18n`. The names are
/// Qt locale names, and the same codes the language setting stores (`ui.language`, the daemon's
/// allowlist in `crates/asobia-rpc/src/methods/settings.rs`). Everything but `en` and `ru` is
/// a machine draft that needs a native speaker's review (`README.md`, "Translations").
const LANGUAGES: &[&str] = &["en", "ru", "zh_CN", "es", "pt_BR", "de", "fr", "ja", "ko"];

/// Sizes of the logo PNGs (`assets/logo/icon/asobia-<size>.png`, made by
/// `assets/logo/build-ico.py`); each goes to `:/icons/asobia-<size>.png` for the window icon.
const ICON_SIZES: &[u32] = &[16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

fn main() {
    let qrc = compile_translations();
    let icons = icon_resources();
    windows_icon_and_libraries();
    let module = QmlModule::new("Asobia.App")
        .qml_files(QML_FILES.iter().copied())
        .qml_file(QmlFile::from("qml/Format.qml").singleton(true))
        .qml_file(QmlFile::from("qml/Colours.qml").singleton(true))
        .depend("QtQuick")
        .depend("Asobia.Kit");
    let builder = CxxQtBuilder::new_qml_module(module)
        .files(["src/backend.rs"])
        .qrc(qrc)
        .qrc(icons)
        .qt_module("Quick")
        .cpp_file("cpp/translations.cpp")
        .cpp_file("cpp/app_support.cpp")
        // Covers decoded small for their colour, on the cover-seed thread (src/cover_seed.rs).
        .cpp_file("cpp/cover_pixels.cpp")
        // The cards of games without a cover, on Qt's loading thread (src/card_art/).
        .cpp_file("cpp/card_painter.cpp")
        // A QObject in C++: moc runs on the header, QML_ELEMENT puts it into Asobia.App.
        .cpp_file("cpp/window_frame.h")
        .cpp_file("cpp/window_frame.cpp")
        // The smoke test's offscreen GPU renderer (its probes and benches only).
        .cpp_file("cpp/render_bench.h")
        .cpp_file("cpp/render_bench.cpp");
    // The live mode (feature qml-live, src/live.rs) only where asked for.
    let builder = if std::env::var_os("CARGO_FEATURE_QML_LIVE").is_some() {
        builder.cpp_file("cpp/live_reload.cpp")
    } else {
        builder
    };
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let trims = trimmed_prefixes();
    let rhi_headers = rhi_include_dir();
    // SAFETY: only adds compiler flags, an include folder and defines to cxx-qt's cc::Build.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            if let Some(dir) = &rhi_headers {
                cc.include(dir);
            }
            // qmlcachegen writes UTF-8 string literals; without /utf-8 MSVC reads them in the
            // ANSI code page and non-ASCII text in compiled bindings turns into mojibake.
            cc.flag_if_supported("/utf-8");
            // Keep the builder's paths out of the binary. Qt headers use `__FILE__` in debug
            // checks (`Q_ASSERT`) and message contexts; with `QT_NO_DEBUG` (what Qt's own
            // release DLLs are built with) those vanish. `/d1trimfile:` (MSVC, tested on
            // 14.44) cuts the given prefixes from `__FILE__` in what remains.
            // `scripts/check-binary.ps1` checks the result.
            if release {
                cc.define("QT_NO_DEBUG", None);
                // The C library's assert() (cxx's header uses it) records a wide __FILE__.
                cc.define("NDEBUG", None);
            }
            for prefix in &trims {
                cc.flag_if_supported(format!("/d1trimfile:{prefix}"));
            }
        })
    };
    builder.build();
}

/// The user's profile (Qt, the cargo registry and the build folder live under it) and the
/// repository root, each with a trailing backslash. Read at build time, never stored.
fn trimmed_prefixes() -> Vec<String> {
    println!("cargo::rerun-if-env-changed=USERPROFILE");
    let repo = std::env::var("CARGO_MANIFEST_DIR")
        .ok()
        .and_then(|dir| Path::new(&dir).parent().map(|p| p.display().to_string()));
    std::env::var("USERPROFILE")
        .ok()
        .into_iter()
        .chain(repo)
        .filter(|p| !p.is_empty())
        // Both spellings: qmake reports Qt's include folders with forward slashes.
        .flat_map(|p| {
            let p = p.trim_end_matches(['\\', '/']).to_string();
            [format!("{p}\\"), format!("{}/", p.replace('\\', "/"))]
        })
        .collect()
}

/// Runs `lrelease` on every `i18n/asobia_<lang>.ts` into `OUT_DIR` and writes a `.qrc` file
/// that puts the results under `:/i18n`. Returns the path of the `.qrc` file.
fn compile_translations() -> PathBuf {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let lrelease = lrelease_path();
    let mut entries = String::new();
    for lang in LANGUAGES {
        let ts = format!("i18n/asobia_{lang}.ts");
        let qm_name = format!("asobia_{lang}.qm");
        println!("cargo::rerun-if-changed={ts}");
        let status = Command::new(&lrelease)
            .args(["-idbased", "-silent", &ts, "-qm"])
            .arg(out_dir.join(&qm_name))
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => panic!("lrelease failed on {ts}: {s}"),
            Err(e) => panic!("cannot run lrelease ({}): {e}", lrelease.display()),
        }
        entries.push_str(&format!("    <file>{qm_name}</file>\n"));
    }
    // The pseudo-language, made from the English file: for the smoke test's text audit, never
    // a choice in the window (`ASOBIA_LANG=pseudo` only).
    let pseudo_ts = out_dir.join("asobia_pseudo.ts");
    let english = match std::fs::read_to_string("i18n/asobia_en.ts") {
        Ok(text) => text,
        Err(e) => panic!("cannot read i18n/asobia_en.ts: {e}"),
    };
    if let Err(e) = std::fs::write(&pseudo_ts, pseudo_ts_from(&english)) {
        panic!("cannot write {}: {e}", pseudo_ts.display());
    }
    let status = Command::new(&lrelease)
        .args(["-idbased", "-silent"])
        .arg(&pseudo_ts)
        .arg("-qm")
        .arg(out_dir.join("asobia_pseudo.qm"))
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("lrelease failed on the pseudo-language: {s}"),
        Err(e) => panic!("cannot run lrelease ({}): {e}", lrelease.display()),
    }
    entries.push_str("    <file>asobia_pseudo.qm</file>\n");
    let qrc = out_dir.join("i18n.qrc");
    let text = format!("<RCC>\n  <qresource prefix=\"/i18n\">\n{entries}  </qresource>\n</RCC>\n");
    if let Err(e) = std::fs::write(&qrc, text) {
        panic!("cannot write {}: {e}", qrc.display());
    }
    qrc
}

/// The English `.ts` with every translation turned into pseudo-text (see `pseudo`).
fn pseudo_ts_from(english: &str) -> String {
    let mut out = String::with_capacity(english.len() * 2);
    // The date patterns (`format.pattern.*`) are Qt format strings, not words: they stay as
    // they are, or the pseudo-language would have no dates.
    let mut keep = false;
    for line in english.lines() {
        if line.contains("<message id=") {
            keep = line.contains("id=\"format.pattern.");
        }
        let mut rest = line;
        // `lupdate` writes each translation on one line: `<translation>text</translation>` or
        // `<numerusform>text</numerusform>`.
        let mut done = false;
        let tags: &[&str] = if keep {
            &[]
        } else {
            &["translation", "numerusform"]
        };
        for tag in tags {
            let close = format!("</{tag}>");
            let open_at = rest.find(&format!("<{tag}"));
            let close_at = rest.rfind(&close);
            if let (Some(open_at), Some(close_at)) = (open_at, close_at)
                && let Some(gt) = rest[open_at..].find('>')
                && open_at + gt < close_at
            {
                let text_at = open_at + gt + 1;
                out.push_str(&rest[..text_at]);
                out.push_str(&pseudo(&rest[text_at..close_at]));
                out.push_str(&rest[close_at..]);
                done = true;
                break;
            }
            rest = line;
        }
        if !done {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// Pseudo-text for one translation (the text of the XML element, entities still escaped):
/// every letter that has an accented twin is replaced by it, about a third of the length is
/// added as `~~~` words, and the whole is bracketed: `[Ĥéļļö ŵöŕļð ~~~]`. Placeholders (`%1`,
/// `%n`, `%L1`) and entities (`&amp;`) pass unchanged. Why: the smoke test's text audit
/// (`qml/TextAudit.qml`) finds a hard-coded string by its missing bracket, clipped text by its
/// missing end, and a layout that cannot take a longer language by the extra third.
fn pseudo(text: &str) -> String {
    const FROM: &str = "aceghijklnorstuwyzACDEGHIJKLNORSTUWYZd";
    const TO: &str = "åçéğĥíĵķļñöŕšţüŵýžÅÇÐÉĞĤÍĴĶĻÑÖŔŠŢÜŴÝŽð";
    let from: Vec<char> = FROM.chars().collect();
    let to: Vec<char> = TO.chars().collect();
    let chars: Vec<char> = text.chars().collect();
    let mut body = String::new();
    let mut shown = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '&'
            && let Some(end) = chars[i..].iter().position(|&x| x == ';')
        {
            body.extend(&chars[i..=i + end]);
            shown += 1;
            i += end + 1;
        } else if c == '%' {
            // `%1`, `%L1`, `%n`: kept whole.
            let mut j = i + 1;
            if chars.get(j) == Some(&'L') {
                j += 1;
            }
            if chars
                .get(j)
                .is_some_and(|x| x.is_ascii_digit() || *x == 'n')
            {
                j += 1;
            }
            body.extend(&chars[i..j]);
            shown += 2;
            i = j;
        } else {
            match from.iter().position(|&x| x == c) {
                Some(at) => body.push(to[at]),
                None => body.push(c),
            }
            shown += 1;
            i += 1;
        }
    }
    let mut extra = (shown * 35).div_ceil(100).max(1);
    body.push(' ');
    while extra > 0 {
        let word = extra.min(4);
        body.push_str(&"~".repeat(word));
        extra -= word;
        if extra > 0 {
            body.push(' ');
            extra -= 1;
        }
    }
    format!("[{body}]")
}

/// Copies the logo PNGs into `OUT_DIR` and writes a `.qrc` file that puts them under
/// `:/icons`. Returns the path of the `.qrc` file.
fn icon_resources() -> PathBuf {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let mut entries = String::new();
    for size in ICON_SIZES {
        let name = format!("asobia-{size}.png");
        let source = format!("../assets/logo/icon/{name}");
        println!("cargo::rerun-if-changed={source}");
        if let Err(e) = std::fs::copy(&source, out_dir.join(&name)) {
            panic!("cannot copy {source}: {e}");
        }
        entries.push_str(&format!("    <file>{name}</file>\n"));
    }
    let qrc = out_dir.join("icons.qrc");
    let text = format!("<RCC>\n  <qresource prefix=\"/icons\">\n{entries}  </qresource>\n</RCC>\n");
    if let Err(e) = std::fs::write(&qrc, text) {
        panic!("cannot write {}: {e}", qrc.display());
    }
    qrc
}

/// Windows: the logo as the exe's icon (Explorer, the taskbar, Alt+Tab), from
/// `assets/logo/asobia.ico` through `asobia-ui.rc`; Qt also gives its windows the resource
/// named `IDI_ICON1` as their class icon. Plus the system libraries the window frame uses.
fn windows_icon_and_libraries() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo::rerun-if-changed=asobia-ui.rc");
    println!("cargo::rerun-if-changed=../assets/logo/asobia.ico");
    // cpp/window_frame.cpp: user32 (windows, messages, metrics), dwmapi
    // (DwmSetWindowAttribute), shell32 (SHAppBarMessage), gdi32 (the background brush).
    println!("cargo::rustc-link-lib=user32");
    println!("cargo::rustc-link-lib=gdi32");
    println!("cargo::rustc-link-lib=dwmapi");
    println!("cargo::rustc-link-lib=shell32");
    #[cfg(windows)]
    if let Err(e) =
        embed_resource::compile("asobia-ui.rc", embed_resource::NONE).manifest_optional()
    {
        panic!("cannot compile asobia-ui.rc: {e}");
    }
}

/// Qt's folder holding `rhi/qrhi.h` (`<headers>/QtGui/<version>/QtGui`): QRhi is public with
/// limited compatibility promises and sits with the private headers. Only the smoke test's
/// `cpp/render_bench.cpp` uses it. Asked from `qmake -query`.
fn rhi_include_dir() -> Option<PathBuf> {
    let qmake = std::env::var_os("QMAKE").unwrap_or_else(|| "qmake".into());
    let query = |key: &str| {
        Command::new(&qmake)
            .args(["-query", key])
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .map(|text| text.trim().to_string())
    };
    let headers = PathBuf::from(query("QT_INSTALL_HEADERS")?);
    let version = query("QT_VERSION")?;
    let dir = headers.join("QtGui").join(version).join("QtGui");
    dir.join("rhi").join("qrhi.h").is_file().then_some(dir)
}

/// `lrelease` next to the `qmake` that cxx-qt-build uses, else from `PATH`.
fn lrelease_path() -> PathBuf {
    println!("cargo::rerun-if-env-changed=QMAKE");
    let exe = if cfg!(windows) {
        "lrelease.exe"
    } else {
        "lrelease"
    };
    std::env::var_os("QMAKE")
        .map(PathBuf::from)
        .and_then(|qmake| qmake.parent().map(|dir| dir.join(exe)))
        .filter(|path| Path::new(path).is_file())
        .unwrap_or_else(|| PathBuf::from(exe))
}
