//! Size and count limits. The Epic launcher's files sit in a folder every
//! program of the user may write to, so a file may be huge or nested
//! without end. Each limit is far above what real files need (a real
//! `.item` file measured in December 2026 is about 2 KiB).

/// One install manifest, `Manifests/<hash>.item`.
pub(crate) const MAX_ITEM_BYTES: u64 = 1024 * 1024;

/// `LauncherInstalled.dat`: one short entry per install.
pub(crate) const MAX_INSTALLED_LIST_BYTES: u64 = 4 * 1024 * 1024;

/// Entries in the `Manifests` folder.
pub(crate) const MAX_DIR_ENTRIES: u32 = 20_000;

/// Manifests read in one scan. They are read one after another, never all
/// at once, and each leaves one small record.
pub(crate) const MAX_ITEMS: usize = 5_000;

/// Entries of `LauncherInstalled.dat` looked at.
pub(crate) const MAX_INSTALLED_LIST_ENTRIES: usize = 20_000;

/// Longest id (`AppName`, namespace, catalog item id). Real ones are 32
/// characters or a short word.
pub(crate) const MAX_ID_CHARS: usize = 64;

/// Longest title and version text kept.
pub(crate) const MAX_TEXT_CHARS: usize = 256;

/// Entries of the string lists of a manifest looked at (`AppCategories`,
/// `CompatibleApps`).
pub(crate) const MAX_LIST_ENTRIES: usize = 64;

/// Issues in one report; the rest is counted in one last issue.
pub(crate) const MAX_ISSUES: usize = 256;
