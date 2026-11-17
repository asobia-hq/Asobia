//! Builds the QML module `Asobia.App` (the window's pages and parts), the Rust `Backend`
//! object, and the translations.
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
    "qml/pages/Library.qml",
    "qml/pages/Game.qml",
    "qml/parts/GameCard.qml",
    "qml/parts/FallbackCover.qml",
];

/// One `.ts` file per language; each becomes `asobia_<lang>.qm` under `:/i18n`.
const LANGUAGES: &[&str] = &["en", "ru"];

fn main() {
    let qrc = compile_translations();
    let module = QmlModule::new("Asobia.App")
        .qml_files(QML_FILES.iter().copied())
        .qml_file(QmlFile::from("qml/Format.qml").singleton(true))
        .depend("QtQuick")
        .depend("Asobia.Kit");
    let builder = CxxQtBuilder::new_qml_module(module)
        .files(["src/backend.rs"])
        .qrc(qrc)
        .qt_module("Quick")
        .cpp_file("cpp/translations.cpp");
    // qmlcachegen writes UTF-8 string literals; without /utf-8 MSVC reads them in the ANSI
    // code page and non-ASCII text in compiled bindings turns into mojibake.
    // SAFETY: only adds a compiler flag to cxx-qt's cc::Build.
    let builder = unsafe {
        builder.cc_builder(|cc| {
            cc.flag_if_supported("/utf-8");
        })
    };
    builder.build();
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
    let qrc = out_dir.join("i18n.qrc");
    let text = format!("<RCC>\n  <qresource prefix=\"/i18n\">\n{entries}  </qresource>\n</RCC>\n");
    if let Err(e) = std::fs::write(&qrc, text) {
        panic!("cannot write {}: {e}", qrc.display());
    }
    qrc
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
