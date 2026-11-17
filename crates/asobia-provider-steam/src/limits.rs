//! Size and count limits. Steam's files are user-writable, so a file may
//! be huge or nested without end; the limits keep a bad file from eating
//! memory or the stack. Each is far above what real files need (sizes
//! measured on a real Steam folder in November 2026 are in the comments).

/// Small text files: `libraryfolders.vdf`, `loginusers.vdf`,
/// `appmanifest_*.acf` (real: around 1 to 10 KiB).
pub(crate) const SMALL_VDF_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// `localconfig.vdf` (real: around 60 to 130 KiB; grows with the library).
pub(crate) const LOCALCONFIG_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// `appcache/appinfo.vdf` (real: about 6 MiB with about 1 200 apps seen;
/// it grows with every app Steam has seen, not measured on a large
/// library). Read whole for now.
pub(crate) const APPINFO_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// Nesting of text VDF objects (real files: at most about 8).
pub(crate) const MAX_VDF_DEPTH: usize = 32;

/// Nesting inside one binary appinfo record (real: about 6).
pub(crate) const MAX_APPINFO_DEPTH: usize = 32;

/// Entries in one folder listing (`steamapps`, `librarycache`).
pub(crate) const MAX_DIR_ENTRIES: u32 = 200_000;

/// Entries in a game's own `librarycache/<appid>` folder or a subfolder.
pub(crate) const MAX_ASSET_ENTRIES: u32 = 1_000;

/// Library folders listed in `libraryfolders.vdf`.
pub(crate) const MAX_LIBRARIES: usize = 64;

/// Accounts from `userdata/` and `loginusers.vdf` together.
pub(crate) const MAX_ACCOUNTS: usize = 256;

/// Issues in one report; the rest is counted in one last issue.
pub(crate) const MAX_ISSUES: usize = 256;
