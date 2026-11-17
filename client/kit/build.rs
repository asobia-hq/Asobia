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
    // qmlcachegen writes UTF-8 string literals; without /utf-8 MSVC reads them in the ANSI
    // code page and non-ASCII text in compiled bindings turns into mojibake.
    // SAFETY: only adds a compiler flag to cxx-qt's cc::Build.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            cc.flag_if_supported("/utf-8");
        })
    };
    builder.build().export();
}
