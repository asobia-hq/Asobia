//! Size and count limits. Steam's files are user-writable, so a file may
//! be huge or nested without end; the limits keep a bad file from eating
//! memory or the stack. Each is far above what real files need (sizes
//! measured on a real Steam folder in November 2026 are in the comments).
//!
//! Memory stays bounded by the limits: a text file costs at most its size
//! plus [`MAX_VDF_PAIRS`] small entries; `appinfo.vdf` costs its size plus
//! one small entry per app (keys are never copied); the v42 shards cost
//! one shard at a time plus one small entry per app.

/// Small text files: `libraryfolders.vdf`, `loginusers.vdf`,
/// `appmanifest_*.acf` (real: around 1 to 10 KiB).
pub(crate) const SMALL_VDF_MAX_BYTES: u64 = 4 * 1024 * 1024;

/// `localconfig.vdf` (real: around 60 to 130 KiB; grows with the
/// library and with chat and friends data).
pub(crate) const LOCALCONFIG_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// `appcache/appinfo.vdf` (real: about 6 MiB with about 1 200 apps seen;
/// it grows with every app Steam has seen, not measured on a large
/// library). Read whole for now.
pub(crate) const APPINFO_MAX_BYTES: u64 = 512 * 1024 * 1024;

/// One v42 shard, `appcache/appinfo/appinfo_XX.vdf` (not measured: no
/// real v42 file was at hand; the v41 file above split 256 ways is about
/// 25 KiB a shard).
pub(crate) const APPINFO_SHARD_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// All v42 shards together: the same budget as the single file.
pub(crate) const APPINFO_SHARDS_MAX_BYTES: u64 = APPINFO_MAX_BYTES;
const _: () = assert!(APPINFO_SHARD_MAX_BYTES <= APPINFO_SHARDS_MAX_BYTES);

/// Entries in the `appcache/appinfo` folder (Steam writes 256 shards).
pub(crate) const MAX_APPINFO_SHARD_DIR_ENTRIES: u32 = 4_096;

/// Pairs in one text VDF file (a real `localconfig.vdf` of 130 KiB has a
/// few thousand). Each pair costs about 56 bytes in the tree, so this
/// caps a tree at roughly 30 MiB plus growth slack.
pub(crate) const MAX_VDF_PAIRS: usize = 500_000;

/// Nesting of text VDF objects (real files: at most about 8).
pub(crate) const MAX_VDF_DEPTH: usize = 32;

/// Steam Cloud entries of one app: `ufs.savefiles` and
/// `ufs.rootoverrides`, each (real: at most 8 save files and a few
/// overrides per app, November 2026).
pub(crate) const MAX_CLOUD_ENTRIES: usize = 64;

/// Platforms of one save file entry, and transforms of one override.
pub(crate) const MAX_CLOUD_LIST: usize = 16;

/// One text of a Steam Cloud entry (a root, a path, a pattern).
pub(crate) const MAX_CLOUD_TEXT_BYTES: usize = 1024;

/// One name of a picture in appinfo (a file under the app's folder on
/// Steam's servers, or a hash; real: at most about 60 bytes). A longer one
/// is not kept.
pub(crate) const MAX_ART_NAME_BYTES: usize = 128;

/// Nesting inside one binary appinfo record (real: about 6).
pub(crate) const MAX_APPINFO_DEPTH: usize = 32;

/// Entries in one folder listing (`steamapps`, `librarycache`).
pub(crate) const MAX_DIR_ENTRIES: u32 = 200_000;

/// Entries in a game's own `librarycache/<appid>` folder or a subfolder.
pub(crate) const MAX_ASSET_ENTRIES: u32 = 1_000;

/// Library folders listed in `libraryfolders.vdf`.
pub(crate) const MAX_LIBRARIES: usize = 64;

/// Copies made from the app lists of libraries that cannot be reached,
/// all libraries together. Those lists come from a user-writable file and
/// cost one copy record each.
pub(crate) const MAX_UNAVAILABLE_COPIES: usize = 20_000;

/// Accounts from `userdata/` and `loginusers.vdf` together.
pub(crate) const MAX_ACCOUNTS: usize = 256;

/// One account avatar, `config/avatarcache/<SteamID64>.png` (real: a
/// 184 x 184 PNG of a few KiB).
pub(crate) const MAX_AVATAR_BYTES: u64 = 4 * 1024 * 1024;

/// Values of `<storeUserId>` in one scan. The save engine expands a rule
/// into at most 64 combinations (`MAX_COMBINATIONS` in `asobia-saves`);
/// Steam rules have one `<storeUserId>` and one `<storeGameId>`, so up to
/// 64 values (32 accounts, two forms each) still expand.
pub(crate) const MAX_STORE_USER_IDS: usize = 64;

/// Issues in one report; the rest is counted in one last issue.
pub(crate) const MAX_ISSUES: usize = 256;
