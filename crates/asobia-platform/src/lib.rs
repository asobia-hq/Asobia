//! Everything that talks to the operating system: known folders, processes,
//! job objects, registry reads, file operations, tray and autostart.
//!
//! This is the only crate allowed to use `windows`/`windows-sys` and
//! OS-specific `cfg` attributes.
