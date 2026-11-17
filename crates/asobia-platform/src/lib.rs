//! Everything that talks to the operating system: known folders, processes,
//! job objects, registry reads, file operations, tray and autostart.
//!
//! This is the only crate allowed to use `windows`/`windows-sys` and
//! OS-specific `cfg` attributes.
//!
//! Unlike the other crates, this one does not forbid `unsafe`: calling the
//! Windows API needs it. Every `unsafe` block must say why it is sound.

pub mod known_folders;
pub mod processes;

pub use known_folders::{KnownFolders, asobia_data_dir, known_folders};
