//! Builds the QML module `Asobia.Kit`: the design system. It knows nothing about games, the
//! daemon or Rust objects; it is QML and fonts only. Being its own crate (and so its own
//! module) keeps rebuilds short: an edit in the app's QML does not recompile the kit.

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
    "qml/FilterChip.qml",
    "qml/InfoChip.qml",
    "qml/SearchBar.qml",
    "qml/NavRail.qml",
    "qml/LoadingIndicator.qml",
    "qml/RoundedImage.qml",
    "qml/EmptyState.qml",
    "qml/Snackbar.qml",
    "qml/ModalSheet.qml",
    "qml/WindowButton.qml",
];

fn main() {
    let module = QmlModule::new("Asobia.Kit")
        .qml_files(COMPONENTS.iter().copied())
        .qml_file(QmlFile::from("qml/Theme.qml").singleton(true))
        .qml_file(QmlFile::from("qml/Shapes.qml").singleton(true))
        .depend("QtQuick");
    let builder = CxxQtBuilder::new_qml_module(module)
        // Fonts are compiled in: qrc:/qt/qml/Asobia/Kit/assets/fonts/...
        .qrc_resources([
            "assets/fonts/RobotoFlex.ttf",
            "assets/fonts/MaterialSymbolsRounded.ttf",
            "assets/fonts/MaterialSymbolsRoundedFilled.ttf",
        ])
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
