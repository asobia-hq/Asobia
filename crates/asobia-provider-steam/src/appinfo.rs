//! Steam's binary appinfo: what Steam knows about every app it has seen.
//! We take only the name, the type (game, tool, DLC...), the parent of a
//! DLC, whether Steam Cloud is set up, which files Steam Cloud syncs
//! (`ufs.savefiles` and `ufs.rootoverrides`, kept as plain text; what they
//! mean is decided in `asobia_saves::steam_cloud`), and the store's art
//! (next section).
//!
//! # Art
//!
//! `common.library_assets_full` names the files of the library's pictures
//! on Steam's servers, under the app's folder, each in `image` (normal
//! size) and `image2x` (double), by language:
//!
//! ```text
//! common
//!   library_assets_full
//!     library_capsule  image { english "library_600x900.jpg", german ... }  image2x { ... }
//!     library_hero     image { english "<40 hex>/library_hero.jpg" }          (newer apps: a hash)
//!     library_logo     image { ... }  logo_position { pinned_position "BottomLeft"
//!                                                     width_pct "36.06" height_pct 100 }
//!   icon        "<40 hex>"   the community icon (a JPEG)
//!   clienticon  "<40 hex>"   the program's icon (an ICO)
//! ```
//!
//! One name per picture is kept: the English normal size, else the English
//! double size, else the first other language's normal size, else its
//! double size. A percent is text or a number (both are seen; a float, type
//! `0x03`, is read too) and is kept rounded. The names are kept as written, within [`MAX_ART_NAME_BYTES`]:
//! what they may be is checked where an address is built (the daemon).
//! `library_assets` (without `_full`) repeats the position and is not read.
//!
//! # Versions
//!
//! The version is the low byte of the magic number, as in Steam's own
//! numbering (and SteamDatabase/SteamAppInfo, whose README is our source
//! for the layout):
//!
//! | Version | Magic | Where | Keys of the KeyValues |
//! |---|---|---|---|
//! | 40 | `0x07564428` | one file, `appcache/appinfo.vdf` | NUL-ended text |
//! | 41 | `0x07564429` | one file, `appcache/appinfo.vdf` | u32 index into the file's string table |
//! | 42 | `0x0756442A` | 256 shards, `appcache/appinfo/appinfo_XX.vdf` | u32 index into the shard's string table |
//!
//! Anything else (39 and older, 43 and newer, not appinfo at all) gives no
//! metadata and an `unknown_format` issue: we never guess at a layout.
//! Version 42 is read in [`shard`]; which files are read is decided in
//! [`files`].
//!
//! # One file: versions 40 and 41
//!
//! Little-endian:
//!
//! ```text
//! header   magic u32, universe u32
//!          v41 only: offset of the key string table, u64
//! records  appid u32 (0 ends the list), size u32, then `size` bytes:
//!          state u32, last update u32, token u64, sha1 [20],
//!          change number u32, sha1 of the data [20], binary KeyValues
//! v41      string table at its offset: count u32, then NUL-ended strings
//! ```
//!
//! # Binary KeyValues
//!
//! A type byte, a key (inline text or a table index, see above), then the
//! value. `0x00` opens an object, `0x08` (or `0x0B`) closes one.
//!
//! | Type | Value |
//! |---|---|
//! | `0x00` | object: pairs until its end byte |
//! | `0x01` | NUL-ended text |
//! | `0x02` | i32 |
//! | `0x03` | f32: read only as the logo's percent, else skipped |
//! | `0x04`, `0x06` | pointer, color: four bytes we skip |
//! | `0x05` | UTF-16 text ended by two zero bytes, skipped |
//! | `0x07` | u64 |
//! | `0x0A` | i64 |
//!
//! # Hostile files
//!
//! The files are user-writable and may be up to 512 MiB together, so:
//! - every read is bounds-checked;
//! - nothing is built as a tree, and no key is ever copied: the walk only
//!   compares keys with the few names we need, and keeps only those
//!   values. A string table is reduced to one byte per string (which of
//!   our names it is, if any), and no list is sized from a count in the
//!   file. Memory is the file itself plus one small entry per app; the
//!   Steam Cloud entries of an app are capped (`MAX_CLOUD_ENTRIES`,
//!   `MAX_CLOUD_TEXT_BYTES` in `limits.rs`), and an app over a cap keeps
//!   none of them (`too_many_entries`);
//! - a broken record is skipped on its own (its size says where the next
//!   one starts); a size that runs past the end stops the read with what
//!   we have.

use std::collections::BTreeMap;

use asobia_api::{CloudRootOverride, CloudSaveFile, LogoPin, LogoPosition, StoreArt};

use crate::limits::{
    MAX_APPINFO_DEPTH, MAX_ART_NAME_BYTES, MAX_CLOUD_ENTRIES, MAX_CLOUD_LIST, MAX_CLOUD_TEXT_BYTES,
};
use crate::numbers::{parse_id, parse_u64};

mod crc32;
mod files;
mod shard;

pub(crate) use files::read_appinfo;

const MAGIC_V40: u32 = 0x0756_4428;
const MAGIC_V41: u32 = 0x0756_4429;

/// Bytes between a record's size field and its KeyValues (versions 40
/// and 41).
const RECORD_HEADER: usize = 4 + 4 + 8 + 20 + 4 + 20;

/// What we keep about one app.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AppInfo {
    pub(crate) name: Option<String>,
    /// `common.type` as Steam writes it (`Game`, `Tool`, `DLC`, `Config`).
    pub(crate) kind: Option<String>,
    /// `common.parent`: for DLC, the game it belongs to.
    pub(crate) parent: Option<u32>,
    /// `Some(true)` if the `ufs` (Steam Cloud) section has a quota or a
    /// file count above 0, `Some(false)` if it has neither, `None` without
    /// `ufs`.
    pub(crate) cloud: Option<bool>,
    /// `ufs.savefiles`: the files Steam Cloud syncs (Auto-Cloud).
    pub(crate) save_files: Vec<CloudSaveFile>,
    /// `ufs.rootoverrides`.
    pub(crate) root_overrides: Vec<CloudRootOverride>,
    /// The app lists more Steam Cloud entries (or longer texts) than we
    /// read: the two lists above are then empty.
    pub(crate) too_many_entries: bool,
    /// `common.category`: the store lists multiplayer and no single-player
    /// mode (an online game, which usually keeps nothing on the computer).
    pub(crate) online_only: bool,
    /// The store's art: `common.library_assets_full`, `icon`, `clienticon`.
    pub(crate) art: StoreArt,
}

/// Steam's store categories that say a game is played with others
/// (multi-player, PvP, co-op, online and LAN kinds, cross-platform play).
const PLAYED_WITH_OTHERS: [u32; 10] = [1, 9, 27, 36, 37, 38, 47, 48, 49, 24];
/// Steam's store category "Single-player".
const SINGLE_PLAYER: u32 = 2;

/// The apps read from one file (or one shard), and how much was lost.
#[derive(Debug, Default)]
pub(crate) struct AppInfoFile {
    pub(crate) apps: BTreeMap<u32, AppInfo>,
    /// Records whose KeyValues could not be read.
    pub(crate) bad_records: u32,
    /// The record list ended early: the file was cut off, or a shard's
    /// index does not hold the number of entries its header promises.
    pub(crate) truncated: bool,
}

impl AppInfoFile {
    /// Keeps a record's info if it says anything; the first record of an
    /// app wins.
    fn keep(&mut self, appid: u32, info: Option<AppInfo>) {
        match info {
            Some(info) if info != AppInfo::default() => {
                self.apps.entry(appid).or_insert(info);
            }
            Some(_) => {}
            None => self.bad_records += 1,
        }
    }
}

/// Why nothing at all could be read from the single file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppInfoError {
    /// A magic number we do not know (a newer Steam, or not appinfo).
    UnknownVersion,
    /// The header or the string table is broken.
    Malformed,
}

/// Parses the single file, versions 40 and 41.
pub(crate) fn parse(data: &[u8]) -> Result<AppInfoFile, AppInfoError> {
    let mut header = Reader::new(data);
    let magic = header.u32().ok_or(AppInfoError::Malformed)?;
    let _universe = header.u32().ok_or(AppInfoError::Malformed)?;
    let (keys, records) = match magic {
        MAGIC_V40 => (Keys::Inline, &data[header.pos..]),
        MAGIC_V41 => {
            let table_at = header.u64().ok_or(AppInfoError::Malformed)?;
            let table_at = usize::try_from(table_at).map_err(|_| AppInfoError::Malformed)?;
            if table_at < header.pos || table_at > data.len() {
                return Err(AppInfoError::Malformed);
            }
            let mut table = Reader::new(&data[table_at..]);
            let count = table.u32().ok_or(AppInfoError::Malformed)?;
            let keys = read_strings(&mut table, count).ok_or(AppInfoError::Malformed)?;
            (Keys::Table(keys), &data[header.pos..table_at])
        }
        _ => return Err(AppInfoError::UnknownVersion),
    };
    Ok(read_records(records, &keys))
}

fn read_records(data: &[u8], keys: &Keys) -> AppInfoFile {
    let mut out = AppInfoFile::default();
    let mut r = Reader::new(data);
    loop {
        let Some(appid) = r.u32() else {
            out.truncated = true;
            break;
        };
        if appid == 0 {
            break;
        }
        let Some(body) = r.u32().and_then(|size| r.take(size as usize)) else {
            out.truncated = true;
            break;
        };
        let info = body
            .get(RECORD_HEADER..)
            .and_then(|kv| read_record(kv, keys));
        out.keep(appid, info);
    }
    out
}

/// The key names we look for, matched without ASCII letter case.
/// Every other key is `Other` and its value is skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Common,
    Ufs,
    Name,
    Type,
    Parent,
    Quota,
    MaxNumFiles,
    SaveFiles,
    RootOverrides,
    Root,
    Path,
    Pattern,
    Recursive,
    Platforms,
    Os,
    OsCompare,
    UseInstead,
    AddPath,
    PathTransforms,
    Find,
    Replace,
    /// `common.category`.
    Category,
    /// `category_2`, single-player (a key stays one byte: the string table
    /// holds one per string, see the memory tests).
    SinglePlayer,
    /// A `category_<n>` of [`PLAYED_WITH_OTHERS`].
    WithOthers,
    LibraryAssetsFull,
    LibraryCapsule,
    LibraryHero,
    LibraryLogo,
    Image,
    Image2x,
    LogoPosition,
    PinnedPosition,
    WidthPct,
    HeightPct,
    Icon,
    ClientIcon,
    /// The language key `english` inside `image`.
    English,
    Other,
}

fn classify(name: &[u8]) -> Key {
    const NAMES: [(&[u8], Key); 34] = [
        (b"common", Key::Common),
        (b"ufs", Key::Ufs),
        (b"name", Key::Name),
        (b"type", Key::Type),
        (b"parent", Key::Parent),
        (b"quota", Key::Quota),
        (b"maxnumfiles", Key::MaxNumFiles),
        (b"savefiles", Key::SaveFiles),
        (b"rootoverrides", Key::RootOverrides),
        (b"root", Key::Root),
        (b"path", Key::Path),
        (b"pattern", Key::Pattern),
        (b"recursive", Key::Recursive),
        (b"platforms", Key::Platforms),
        (b"os", Key::Os),
        (b"oscompare", Key::OsCompare),
        (b"useinstead", Key::UseInstead),
        (b"addpath", Key::AddPath),
        (b"pathtransforms", Key::PathTransforms),
        (b"find", Key::Find),
        (b"replace", Key::Replace),
        (b"library_assets_full", Key::LibraryAssetsFull),
        (b"library_capsule", Key::LibraryCapsule),
        (b"library_hero", Key::LibraryHero),
        (b"library_logo", Key::LibraryLogo),
        (b"image", Key::Image),
        (b"image2x", Key::Image2x),
        (b"logo_position", Key::LogoPosition),
        (b"pinned_position", Key::PinnedPosition),
        (b"width_pct", Key::WidthPct),
        (b"height_pct", Key::HeightPct),
        (b"icon", Key::Icon),
        (b"clienticon", Key::ClientIcon),
        (b"english", Key::English),
    ];
    if name.eq_ignore_ascii_case(b"category") {
        return Key::Category;
    }
    if let Some(digits) = name.strip_prefix(b"category_")
        && !digits.is_empty()
        && digits.len() <= 6
        && digits.iter().all(u8::is_ascii_digit)
        && let Some(id) = std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse::<u32>().ok())
    {
        if id == SINGLE_PLAYER {
            return Key::SinglePlayer;
        }
        if PLAYED_WITH_OTHERS.contains(&id) {
            return Key::WithOthers;
        }
    }
    NAMES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map_or(Key::Other, |&(_, key)| key)
}

/// How keys are written: inline text (v40), or indexes into a string
/// table (v41, v42), kept as one [`Key`] per string.
enum Keys {
    Inline,
    Table(Vec<Key>),
}

/// `count` NUL-ended strings, as one [`Key`] each. The list grows as
/// strings are read, never from the count in the file, so it is never
/// longer than the table has bytes.
fn read_strings(r: &mut Reader<'_>, count: u32) -> Option<Vec<Key>> {
    let mut keys = Vec::new();
    for _ in 0..count {
        keys.push(classify(r.cstr()?));
    }
    Some(keys)
}

fn read_key(r: &mut Reader<'_>, keys: &Keys) -> Option<Key> {
    match keys {
        Keys::Inline => Some(classify(r.cstr()?)),
        Keys::Table(table) => table.get(r.u32()? as usize).copied(),
    }
}

/// Where the walk is inside one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    /// The record's top level, which holds one object (`appinfo`).
    Root,
    /// Inside that object.
    App,
    /// `appinfo.common`.
    Common,
    /// `appinfo.ufs`.
    Ufs,
    /// `ufs.savefiles`: a list of entries.
    SaveFiles,
    /// One entry of `ufs.savefiles`.
    SaveFile,
    /// `platforms` of a save file entry: every text value is a platform.
    Platforms,
    /// `ufs.rootoverrides`: a list of overrides.
    Overrides,
    /// One override.
    Override,
    /// `pathtransforms` of an override: a list of transforms.
    Transforms,
    /// One transform (`find`, `replace`).
    Transform,
    /// `appinfo.common.category`: `category_<n>` keys.
    Categories,
    /// `appinfo.common.library_assets_full`.
    Assets,
    /// One picture of it.
    Asset(ArtKind),
    /// Its `image` (normal size, `false`) or `image2x` (`true`): one file
    /// name per language.
    Image(ArtKind, bool),
    /// The logo's `logo_position`.
    LogoPosition,
    /// Anywhere else: values are skipped.
    Skip,
}

/// The pictures of `library_assets_full` we keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ArtKind {
    Cover,
    Hero,
    Logo,
}

impl ArtKind {
    fn index(self) -> usize {
        match self {
            ArtKind::Cover => 0,
            ArtKind::Hero => 1,
            ArtKind::Logo => 2,
        }
    }
}

/// The names one picture was found under: `[normal, double]`, each
/// `(English, the first other language)`.
type Names = [(Option<String>, Option<String>); 2];

/// What one record says, collected during the walk.
#[derive(Default)]
struct Found {
    info: AppInfo,
    ufs_seen: bool,
    quota: u64,
    max_files: u64,
    /// The save file entry, override and transform being read.
    file: CloudSaveFile,
    over: CloudRootOverride,
    transform: (String, String),
    /// `common.category` lists single-player / a way to play with others.
    single_player: bool,
    with_others: bool,
    /// The names of the cover, the hero and the logo ([`ArtKind::index`]).
    art_names: [Names; 3],
    /// `logo_position`: the pin's word, and the box in percent.
    pin: Option<LogoPin>,
    width_pct: Option<u16>,
    height_pct: Option<u16>,
}

/// The binary KeyValues of one app. `None` if they are broken.
fn read_record(data: &[u8], keys: &Keys) -> Option<AppInfo> {
    let mut r = Reader::new(data);
    let mut found = Found::default();
    walk(&mut r, keys, Section::Root, 0, &mut found)?;
    let mut info = found.info;
    info.online_only = found.with_others && !found.single_player;
    if found.ufs_seen {
        info.cloud = Some(found.quota > 0 || found.max_files > 0);
    }
    if info.too_many_entries {
        info.save_files.clear();
        info.root_overrides.clear();
    }
    let [cover, hero, logo] = found.art_names;
    info.art.cover = one_name(cover);
    info.art.hero = one_name(hero);
    info.art.logo = one_name(logo);
    info.art.logo_position =
        found
            .pin
            .filter(|pin| *pin != LogoPin::Unknown)
            .map(|pin| LogoPosition {
                pin,
                width_pct: found.width_pct,
                height_pct: found.height_pct,
            });
    Some(info)
}

/// The one name a picture keeps (see "Art" in the module docs).
fn one_name([normal, double]: Names) -> Option<String> {
    normal.0.or(double.0).or(normal.1).or(double.1)
}

/// `pinned_position` as a pin; one we do not know is [`LogoPin::Unknown`].
fn pin_of(value: &[u8]) -> LogoPin {
    const PINS: [(&[u8], LogoPin); 4] = [
        (b"BottomLeft", LogoPin::BottomLeft),
        (b"UpperCenter", LogoPin::UpperCenter),
        (b"CenterCenter", LogoPin::CenterCenter),
        (b"BottomCenter", LogoPin::BottomCenter),
    ];
    PINS.iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(value))
        .map_or(LogoPin::Unknown, |&(_, pin)| pin)
}

/// The most a percent of the logo's box is kept at (real: up to about 150).
const MAX_PCT: f64 = 1000.0;

/// A percent written as text (`"36.06"`, `"100"`), rounded; `None` for
/// anything else, for 0 and below, and past [`MAX_PCT`].
fn pct_of_text(value: &[u8]) -> Option<u16> {
    let number: f64 = std::str::from_utf8(value).ok()?.trim().parse().ok()?;
    pct_of(number)
}

fn pct_of(number: f64) -> Option<u16> {
    if !number.is_finite() || number <= 0.0 || number > MAX_PCT {
        return None;
    }
    // Within 0..=1000 after the check, so the cast cannot wrap.
    let rounded = number.round() as u16;
    (rounded > 0).then_some(rounded)
}

/// Reads pairs until the end byte of the current object.
fn walk(
    r: &mut Reader<'_>,
    keys: &Keys,
    section: Section,
    depth: usize,
    found: &mut Found,
) -> Option<()> {
    let mut app_seen = false;
    loop {
        let kind = r.u8()?;
        if kind == 0x08 || kind == 0x0B {
            return Some(());
        }
        let key = read_key(r, keys)?;
        match kind {
            0x00 => {
                if depth + 1 > MAX_APPINFO_DEPTH {
                    return None;
                }
                let child = match (section, key) {
                    (Section::Root, _) if !app_seen => Section::App,
                    (Section::App, Key::Common) => Section::Common,
                    (Section::App, Key::Ufs) => Section::Ufs,
                    (Section::Common, Key::Category) => Section::Categories,
                    (Section::Ufs, Key::SaveFiles) => Section::SaveFiles,
                    (Section::Ufs, Key::RootOverrides) => Section::Overrides,
                    (Section::SaveFiles, _) => Section::SaveFile,
                    (Section::SaveFile, Key::Platforms) => Section::Platforms,
                    (Section::Overrides, _) => Section::Override,
                    (Section::Override, Key::PathTransforms) => Section::Transforms,
                    (Section::Transforms, _) => Section::Transform,
                    (Section::Common, Key::LibraryAssetsFull) => Section::Assets,
                    (Section::Assets, Key::LibraryCapsule) => Section::Asset(ArtKind::Cover),
                    (Section::Assets, Key::LibraryHero) => Section::Asset(ArtKind::Hero),
                    (Section::Assets, Key::LibraryLogo) => Section::Asset(ArtKind::Logo),
                    (Section::Asset(kind), Key::Image) => Section::Image(kind, false),
                    (Section::Asset(kind), Key::Image2x) => Section::Image(kind, true),
                    (Section::Asset(ArtKind::Logo), Key::LogoPosition) => Section::LogoPosition,
                    _ => Section::Skip,
                };
                app_seen |= section == Section::Root;
                if child == Section::Ufs {
                    found.ufs_seen = true;
                }
                found.open(child);
                walk(r, keys, child, depth + 1, found)?;
                found.close(child);
            }
            0x01 => found.text(section, key, r.cstr()?),
            0x02 => found.number(
                section,
                key,
                u64::try_from(i32::from_le_bytes(r.array()?)).ok(),
            ),
            0x07 => found.number(section, key, Some(r.u64()?)),
            0x0A => found.number(
                section,
                key,
                u64::try_from(i64::from_le_bytes(r.array()?)).ok(),
            ),
            // A float: only a percent of the logo's box is kept of one.
            0x03 => found.float(section, key, f32::from_le_bytes(r.array()?)),
            // pointer, color: four bytes we do not use
            0x04 | 0x06 => {
                r.take(4)?;
            }
            0x05 => r.skip_wide_string()?,
            _ => return None,
        }
    }
}

impl Found {
    /// A Steam Cloud entry starts: a fresh one is filled.
    fn open(&mut self, section: Section) {
        match section {
            Section::SaveFile => self.file = CloudSaveFile::default(),
            Section::Override => self.over = CloudRootOverride::default(),
            Section::Transform => self.transform = (String::new(), String::new()),
            _ => {}
        }
    }

    /// A Steam Cloud entry ends: it is kept, within the caps.
    fn close(&mut self, section: Section) {
        let info = &mut self.info;
        match section {
            Section::SaveFile => {
                let file = std::mem::take(&mut self.file);
                if info.save_files.len() >= MAX_CLOUD_ENTRIES {
                    info.too_many_entries = true;
                } else if !file.root.is_empty() {
                    info.save_files.push(file);
                }
            }
            Section::Override => {
                let over = std::mem::take(&mut self.over);
                if info.root_overrides.len() >= MAX_CLOUD_ENTRIES {
                    info.too_many_entries = true;
                } else if !over.root.is_empty() {
                    info.root_overrides.push(over);
                }
            }
            Section::Transform => {
                let transform = std::mem::take(&mut self.transform);
                if self.over.path_transforms.len() >= MAX_CLOUD_LIST {
                    info.too_many_entries = true;
                } else {
                    self.over.path_transforms.push(transform);
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, section: Section, key: Key, value: &[u8]) {
        if matches!(
            section,
            Section::SaveFile | Section::Platforms | Section::Override | Section::Transform
        ) {
            self.cloud_text(section, key, value);
            return;
        }
        if section == Section::Categories {
            self.category(key, value != b"0");
            return;
        }
        if matches!(section, Section::Image(..) | Section::LogoPosition)
            || (section == Section::Common && matches!(key, Key::Icon | Key::ClientIcon))
        {
            self.art_text(section, key, value);
            return;
        }
        let text = || String::from_utf8_lossy(value).into_owned();
        match (section, key) {
            (Section::Common, Key::Name) if self.info.name.is_none() => {
                self.info.name = Some(text())
            }
            (Section::Common, Key::Type) if self.info.kind.is_none() => {
                self.info.kind = Some(text())
            }
            (Section::Common, Key::Parent) => {
                let parent = std::str::from_utf8(value).ok().and_then(parse_id);
                self.info.parent = self.info.parent.or(parent);
            }
            (Section::Ufs, Key::Quota | Key::MaxNumFiles) => {
                let number = std::str::from_utf8(value).ok().and_then(parse_u64);
                self.number(section, key, number);
            }
            _ => {}
        }
    }

    /// A text value inside a Steam Cloud entry. Only the fields we keep are
    /// copied; one longer than [`MAX_CLOUD_TEXT_BYTES`] marks the app.
    fn cloud_text(&mut self, section: Section, key: Key, value: &[u8]) {
        let kept = matches!(
            (section, key),
            (
                Section::SaveFile,
                Key::Root | Key::Path | Key::Pattern | Key::Recursive
            ) | (Section::Platforms, _)
                | (
                    Section::Override,
                    Key::Root | Key::Os | Key::OsCompare | Key::UseInstead | Key::AddPath
                )
                | (Section::Transform, Key::Find | Key::Replace)
        );
        if !kept {
            return;
        }
        if value.len() > MAX_CLOUD_TEXT_BYTES {
            self.info.too_many_entries = true;
            return;
        }
        let text = String::from_utf8_lossy(value).into_owned();
        match (section, key) {
            (Section::SaveFile, Key::Root) => self.file.root = text,
            (Section::SaveFile, Key::Path) => self.file.path = text,
            (Section::SaveFile, Key::Pattern) => self.file.pattern = text,
            (Section::SaveFile, Key::Recursive) => {
                self.file.recursive = parse_u64(&text).is_some_and(|n| n != 0);
            }
            (Section::Platforms, _) => {
                if self.file.platforms.len() >= MAX_CLOUD_LIST {
                    self.info.too_many_entries = true;
                } else {
                    self.file.platforms.push(text);
                }
            }
            (Section::Override, Key::Root) => self.over.root = text,
            (Section::Override, Key::Os) => self.over.os = Some(text),
            (Section::Override, Key::OsCompare) => self.over.os_compare = Some(text),
            (Section::Override, Key::UseInstead) => self.over.use_instead = Some(text),
            (Section::Override, Key::AddPath) => self.over.add_path = Some(text),
            (Section::Transform, Key::Find) => self.transform.0 = text,
            (Section::Transform, Key::Replace) => self.transform.1 = text,
            _ => {}
        }
    }

    /// A text value of the art: a picture's name, the logo's place, an icon.
    fn art_text(&mut self, section: Section, key: Key, value: &[u8]) {
        let name = || {
            (!value.is_empty() && value.len() <= MAX_ART_NAME_BYTES)
                .then(|| String::from_utf8_lossy(value).into_owned())
        };
        match (section, key) {
            (Section::Image(kind, double), _) => {
                let slot = &mut self.art_names[kind.index()][usize::from(double)];
                if key == Key::English {
                    slot.0 = slot.0.take().or_else(name);
                } else {
                    slot.1 = slot.1.take().or_else(name);
                }
            }
            (Section::LogoPosition, Key::PinnedPosition) => {
                self.pin = self.pin.or(Some(pin_of(value)));
            }
            (Section::LogoPosition, Key::WidthPct) => {
                self.width_pct = self.width_pct.or_else(|| pct_of_text(value));
            }
            (Section::LogoPosition, Key::HeightPct) => {
                self.height_pct = self.height_pct.or_else(|| pct_of_text(value));
            }
            (Section::Common, Key::Icon) => {
                self.info.art.icon = self.info.art.icon.take().or_else(name);
            }
            (Section::Common, Key::ClientIcon) => {
                self.info.art.client_icon = self.info.art.client_icon.take().or_else(name);
            }
            _ => {}
        }
    }

    /// A float value: a percent of the logo's box, rounded; any other is not used.
    fn float(&mut self, section: Section, key: Key, value: f32) {
        match (section, key) {
            (Section::LogoPosition, Key::WidthPct) => {
                self.width_pct = self.width_pct.or_else(|| pct_of(f64::from(value)));
            }
            (Section::LogoPosition, Key::HeightPct) => {
                self.height_pct = self.height_pct.or_else(|| pct_of(f64::from(value)));
            }
            _ => {}
        }
    }

    /// A number value. Negative numbers come in as `None`.
    /// One `category_<n>` that is set.
    fn category(&mut self, key: Key, set: bool) {
        match key {
            Key::SinglePlayer => self.single_player |= set,
            Key::WithOthers => self.with_others |= set,
            _ => {}
        }
    }

    fn number(&mut self, section: Section, key: Key, value: Option<u64>) {
        let Some(value) = value else {
            return;
        };
        match (section, key) {
            (Section::Categories, _) => self.category(key, value != 0),
            (Section::SaveFile, Key::Recursive) => self.file.recursive = value != 0,
            (Section::Common, Key::Parent) => {
                let parent = u32::try_from(value).ok().filter(|&p| p != 0);
                self.info.parent = self.info.parent.or(parent);
            }
            (Section::LogoPosition, Key::WidthPct) => {
                self.width_pct = self.width_pct.or_else(|| pct_of(value as f64));
            }
            (Section::LogoPosition, Key::HeightPct) => {
                self.height_pct = self.height_pct.or_else(|| pct_of(value as f64));
            }
            (Section::Ufs, Key::Quota) => self.quota = self.quota.max(value),
            (Section::Ufs, Key::MaxNumFiles) => self.max_files = self.max_files.max(value),
            _ => {}
        }
    }
}

/// A cursor over bytes where every read checks the bounds.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// The bytes not read yet.
    fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or_default()
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let bytes = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(bytes)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.array()?))
    }

    /// The bytes of a NUL-ended string, borrowed, without the NUL.
    fn cstr(&mut self) -> Option<&'a [u8]> {
        let rest = self.data.get(self.pos..)?;
        let len = rest.iter().position(|&b| b == 0)?;
        self.pos += len + 1;
        Some(&rest[..len])
    }

    /// A UTF-16 string ended by two zero bytes.
    fn skip_wide_string(&mut self) -> Option<()> {
        while self.array::<2>()? != [0, 0] {}
        Some(())
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) mod writer;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod art_tests;
