//! Builds the QML module `Asobia.Kit`: the design system. It knows nothing about games, the
//! daemon or Rust objects; it is QML and fonts only. Being its own crate (and so its own
//! module) keeps rebuilds short: an edit in the app's QML does not recompile the kit.

use std::path::PathBuf;
use std::process::Command;

use cxx_qt_build::{CxxQtBuilder, QmlFile, QmlModule};

/// Every component of the kit. Singletons are listed separately below.
const COMPONENTS: &[&str] = &[
    "qml/Spring.qml",
    "qml/Surface.qml",
    "qml/MorphShape.qml",
    "qml/M3Text.qml",
    "qml/Icon.qml",
    "qml/StateLayer.qml",
    "qml/FocusRing.qml",
    "qml/Tooltip.qml",
    "qml/IconButton.qml",
    "qml/Badge.qml",
    "qml/Button.qml",
    "qml/TonalButton.qml",
    "qml/ExtendedFab.qml",
    "qml/ButtonGroup.qml",
    "qml/Switch.qml",
    "qml/SettingRow.qml",
    "qml/SectionHeader.qml",
    "qml/BrandMark.qml",
    "qml/FilterChip.qml",
    "qml/InfoChip.qml",
    "qml/SearchBar.qml",
    "qml/NavRail.qml",
    "qml/LoadingIndicator.qml",
    "qml/RoundedImage.qml",
    "qml/EmptyState.qml",
    "qml/Snackbar.qml",
    "qml/ModalSheet.qml",
    "qml/ModalDialog.qml",
    "qml/Menu.qml",
    "qml/Marquee.qml",
    "qml/WindowButton.qml",
    "qml/VideoSurface.qml",
    "qml/VideoLayer.qml",
    "qml/ClipWindow.qml",
    "qml/RoundClip.qml",
    "qml/ImageWindow.qml",
    "qml/PaneLayout.qml",
    "qml/TopBar.qml",
    "qml/ScrollEnd.qml",
    "qml/FocusReveal.qml",
    "qml/ColourSpring.qml",
    "qml/ProgressMotion.qml",
    "qml/ProgressLine.qml",
    "qml/CircularProgress.qml",
    "qml/PlayPill.qml",
    "qml/ChoiceCard.qml",
    "qml/SidePane.qml",
];

/// Shaders compiled with Qt's `qsb` into `qrc:/qt/qml/Asobia/Kit/shaders/<name>.qsb`.
const SHADERS: &[&str] = &["roundclip.frag", "windowclip.frag", "herofade.frag"];

fn main() {
    let shaders = compile_shaders();
    let module = QmlModule::new("Asobia.Kit")
        .qml_files(COMPONENTS.iter().copied())
        .qml_file(QmlFile::from("qml/Theme.qml").singleton(true))
        .qml_file(QmlFile::from("qml/Shapes.qml").singleton(true))
        .qml_file(QmlFile::from("qml/Modals.qml").singleton(true))
        .qml_file(QmlFile::from("qml/DrawnGlyphs.qml").singleton(true))
        .depend("QtQuick");
    let builder = CxxQtBuilder::new_qml_module(module)
        // Fonts are compiled in: qrc:/qt/qml/Asobia/Kit/assets/fonts/...
        .qrc_resources([
            "assets/fonts/RobotoFlex.ttf",
            "assets/fonts/MaterialSymbolsRounded.ttf",
            "assets/fonts/MaterialSymbolsRoundedFilled.ttf",
        ])
        .qrc(shaders)
        .qt_module("Quick");
    let release = std::env::var("PROFILE").as_deref() == Ok("release");
    let trims = trimmed_prefixes();
    // SAFETY: only adds compiler flags and a define to cxx-qt's cc::Build.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            // qmlcachegen writes UTF-8 string literals; without /utf-8 MSVC reads them in the
            // ANSI code page and non-ASCII text in compiled bindings turns into mojibake.
            cc.flag_if_supported("/utf-8");
            // Keep the builder's paths out of the binary (same as the app's build.rs).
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
    builder.build().export();
}

/// Runs Qt's `qsb` (next to `qmake`, from the qtshadertools module) on every shader in
/// `shaders/` into `OUT_DIR` and writes a `.qrc` file that puts the results under
/// `/qt/qml/Asobia/Kit/shaders`. `--qt6` makes the variants Qt Quick needs: SPIR-V, GLSL (ES 100,
/// 120, 150), HLSL 5.0 for Direct3D and MSL 1.2 for Metal. `qsb` is a build tool (GPL with the
/// Qt exception for its output): it runs here and is not shipped. Returns the `.qrc` path.
fn compile_shaders() -> PathBuf {
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let qsb = tool_path("qsb");
    let mut entries = String::new();
    for name in SHADERS {
        let source = format!("shaders/{name}");
        println!("cargo::rerun-if-changed={source}");
        let output = format!("{name}.qsb");
        let status = Command::new(&qsb)
            .args(["--qt6", "-o"])
            .arg(out_dir.join(&output))
            .arg(&source)
            .status();
        match status {
            Ok(s) if s.success() => {}
            Ok(s) => panic!("qsb failed on {source}: {s}"),
            Err(e) => panic!("cannot run qsb ({}): {e}", qsb.display()),
        }
        entries.push_str(&format!("    <file>{output}</file>\n"));
    }
    let qrc = out_dir.join("shaders.qrc");
    let text = format!(
        "<RCC>\n  <qresource prefix=\"/qt/qml/Asobia/Kit/shaders\">\n{entries}  </qresource>\n</RCC>\n"
    );
    if let Err(e) = std::fs::write(&qrc, text) {
        panic!("cannot write {}: {e}", qrc.display());
    }
    qrc
}

/// A Qt tool next to the `qmake` that cxx-qt-build uses, else from `PATH`.
fn tool_path(name: &str) -> PathBuf {
    println!("cargo::rerun-if-env-changed=QMAKE");
    let exe = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    std::env::var_os("QMAKE")
        .map(PathBuf::from)
        .and_then(|qmake| qmake.parent().map(|dir| dir.join(&exe)))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(exe))
}

/// The user's profile and the repository root, each with a trailing backslash, for
/// `/d1trimfile:`. Read at build time, never stored.
fn trimmed_prefixes() -> Vec<String> {
    println!("cargo::rerun-if-env-changed=USERPROFILE");
    let repo = std::env::var("CARGO_MANIFEST_DIR").ok().and_then(|dir| {
        std::path::Path::new(&dir)
            .ancestors()
            .nth(2)
            .map(|p| p.display().to_string())
    });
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
