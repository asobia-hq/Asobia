//! Everything that talks to the operating system: known folders, processes,
//! job objects, the local channel to the daemon, the provider host (file
//! and registry reads), background processes, the files the user hands over
//! as games (`game_file`: shortcuts, a program's version info and icon) and
//! the system's file dialog (`file_picker`), later tray and autostart.
//!
//! This is the only crate allowed to use `windows`/`windows-sys` and
//! OS-specific `cfg` attributes.
//!
//! Unlike the other crates, this one does not forbid `unsafe`: calling the
//! Windows API needs it. Every `unsafe` block must say why it is sound.

pub mod background;
pub mod channel;
pub mod file_picker;
pub mod game_file;
pub mod host;
pub mod known_folders;
pub mod links;
pub mod opener;
pub mod plain_dir;
pub mod processes;
pub mod same_place;

pub use host::LocalHost;
pub use known_folders::{KnownFolders, asobia_data_dir, known_folders};

/// The operating system this build runs on, in the words of the provider
/// contract. Other crates ask here instead of using `cfg` themselves.
pub fn host_os() -> asobia_api::HostOs {
    if cfg!(windows) {
        asobia_api::HostOs::Windows
    } else if cfg!(target_os = "macos") {
        asobia_api::HostOs::MacOs
    } else {
        asobia_api::HostOs::Linux
    }
}
