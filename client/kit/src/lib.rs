//! `Asobia.Kit`, the design system of the Asobia window, as a QML module.
//!
//! There is no Rust API: the build script compiles the QML files and fonts into this crate,
//! and the app crate links it (`extern crate asobia_ui_kit;`) so that `import Asobia.Kit`
//! works. The components and their rules are described in `qml/Theme.qml` and in the client
//! README.

#![forbid(unsafe_code)]

// Link the CXX-Qt runtime explicitly. The QML build also reads its native
// module metadata from direct dependencies, even without Rust bridge types.
use cxx_qt as _;
