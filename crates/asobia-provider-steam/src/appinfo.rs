//! Steam's binary appinfo: what Steam knows about every app it has seen.
//! We take only the name, the type (game, tool, DLC...), the parent of a
//! DLC and whether Steam Cloud is set up.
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
//! | `0x03`, `0x04`, `0x06` | float, pointer, color: four bytes we skip |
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
//!   file. Memory is the file itself plus one small entry per app;
//! - a broken record is skipped on its own (its size says where the next
//!   one starts); a size that runs past the end stops the read with what
//!   we have.

use std::collections::BTreeMap;

use crate::limits::MAX_APPINFO_DEPTH;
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
}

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
    Other,
}

fn classify(name: &[u8]) -> Key {
    const NAMES: [(&[u8], Key); 7] = [
        (b"common", Key::Common),
        (b"ufs", Key::Ufs),
        (b"name", Key::Name),
        (b"type", Key::Type),
        (b"parent", Key::Parent),
        (b"quota", Key::Quota),
        (b"maxnumfiles", Key::MaxNumFiles),
    ];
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
    /// Anywhere else: values are skipped.
    Skip,
}

/// What one record says, collected during the walk.
#[derive(Default)]
struct Found {
    info: AppInfo,
    ufs_seen: bool,
    quota: u64,
    max_files: u64,
}

/// The binary KeyValues of one app. `None` if they are broken.
fn read_record(data: &[u8], keys: &Keys) -> Option<AppInfo> {
    let mut r = Reader::new(data);
    let mut found = Found::default();
    walk(&mut r, keys, Section::Root, 0, &mut found)?;
    let mut info = found.info;
    if found.ufs_seen {
        info.cloud = Some(found.quota > 0 || found.max_files > 0);
    }
    Some(info)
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
                    _ => Section::Skip,
                };
                app_seen |= section == Section::Root;
                if child == Section::Ufs {
                    found.ufs_seen = true;
                }
                walk(r, keys, child, depth + 1, found)?;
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
            // float, pointer, color: four bytes we do not use
            0x03 | 0x04 | 0x06 => {
                r.take(4)?;
            }
            0x05 => r.skip_wide_string()?,
            _ => return None,
        }
    }
}

impl Found {
    fn text(&mut self, section: Section, key: Key, value: &[u8]) {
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

    /// A number value. Negative numbers come in as `None`.
    fn number(&mut self, section: Section, key: Key, value: Option<u64>) {
        let Some(value) = value else {
            return;
        };
        match (section, key) {
            (Section::Common, Key::Parent) => {
                let parent = u32::try_from(value).ok().filter(|&p| p != 0);
                self.info.parent = self.info.parent.or(parent);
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
