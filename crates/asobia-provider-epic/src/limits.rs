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

/// The launcher's catalog cache, `Catalog/catcache.bin` (base64 of JSON; a
/// real one measured in December 2026 is about 350 KiB for some 250 items).
pub(crate) const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

/// Catalog items looked at; one more and the file is refused.
pub(crate) const MAX_CATALOG_ITEMS: usize = 50_000;

/// Images kept of one catalog item (a real item has two to a dozen).
pub(crate) const MAX_IMAGES_PER_ITEM: usize = 64;

/// Pictures one game's copy record carries (it uses two).
pub(crate) const MAX_PICTURES_PER_GAME: usize = 8;

/// Longest picture address kept.
pub(crate) const MAX_URL_CHARS: usize = 2048;

/// The new launcher's install list, `installations.jsonl`:
/// one short line per install and a line more per change (a real one
/// measured in December 2026 is about 1 KiB for two games).
pub(crate) const MAX_V2_LIST_BYTES: u64 = 16 * 1024 * 1024;

/// One line of `installations.jsonl` (a real one is about 500 bytes).
pub(crate) const MAX_V2_LINE_BYTES: usize = 64 * 1024;

/// Lines of `installations.jsonl` looked at; past it the scan is incomplete.
pub(crate) const MAX_V2_LINES: usize = 100_000;

/// The new launcher's catalog cache, `cache/prod/catalog-cache.json` (plain
/// JSON; a real one measured in December 2026 is about 160 KiB for some 70
/// items).
pub(crate) const MAX_V2_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

/// A picture the new launcher keeps on disk (`images/`): a real cover is
/// about 100 KiB, a wide picture about 300 KiB.
pub(crate) const MAX_LOCAL_PICTURE_BYTES: u64 = 16 * 1024 * 1024;

/// Installs of the new launcher's list looked at (as many as old manifests,
/// [`MAX_ITEMS`]); past it the scan is incomplete. With [`MAX_OWNED_GAMES`]
/// it keeps the report below the line limit of the plugin's channel (64 MiB)
/// for paths up to Windows' usual 260 characters
/// (`a_scan_at_the_epic_providers_caps_fits` in `asobia-plugin`).
pub(crate) const MAX_V2_INSTALLS: usize = MAX_ITEMS;

/// One file of an account folder of the new launcher (`library-cache.json`,
/// `platform-availability-cache.json`; a real list measured in December 2026
/// is about 35 KiB for some 60 owned games).
pub(crate) const MAX_OWNED_LIST_BYTES: u64 = 16 * 1024 * 1024;

/// Items of the owned list (and entries of the availability list) looked at;
/// past it the owned list is not whole.
pub(crate) const MAX_OWNED_ENTRIES: usize = 20_000;

/// Copies of owned games that are not installed one scan gives (as many as
/// installs, [`MAX_ITEMS`]): past it the owned list is not whole. See
/// [`MAX_V2_INSTALLS`] for the report's size.
pub(crate) const MAX_OWNED_GAMES: usize = MAX_ITEMS;
