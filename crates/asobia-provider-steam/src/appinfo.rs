//! The binary `appcache/appinfo.vdf`: what Steam knows about every app it
//! has seen. We take only the name, the type (game, tool, DLC...), the
//! parent of a DLC and whether Steam Cloud is set up.
//!
//! Layout (little-endian), versions 28 and 29:
//!
//! ```text
//! header   magic u32 (0x07564428 = v28, 0x07564429 = v29), universe u32
//!          v29 only: offset of the key string table, u64
//! records  appid u32 (0 ends the list), size u32, then `size` bytes:
//!          state u32, last update u32, token u64, sha1 [20],
//!          change number u32, sha1 of the data [20], binary KeyValues
//! v29      string table at its offset: count u32, then NUL-ended strings
//! ```
//!
//! Binary KeyValues: a type byte, a key (v28: NUL-ended text; v29: u32
//! index into the string table), then the value. `0x00` opens an object,
//! `0x08` (or `0x0B`) closes one.
//!
//! The file is user-writable, so every read is bounds-checked. A broken
//! record is skipped on its own (its size says where the next one starts);
//! a size that runs past the end stops the read with what we have.

use std::collections::BTreeMap;

use crate::kv::Kv;
use crate::limits::MAX_APPINFO_DEPTH;

const MAGIC_V28: u32 = 0x0756_4428;
const MAGIC_V29: u32 = 0x0756_4429;

/// Bytes between a record's size field and its KeyValues.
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
    /// file count, `Some(false)` if it has neither, `None` without `ufs`.
    pub(crate) cloud: Option<bool>,
}

/// The apps read from the file, and how much was lost.
#[derive(Debug, Default)]
pub(crate) struct AppInfoFile {
    pub(crate) apps: BTreeMap<u32, AppInfo>,
    /// Records whose KeyValues could not be read.
    pub(crate) bad_records: u32,
    /// The file ended in the middle of the record list.
    pub(crate) truncated: bool,
}

/// Why nothing at all could be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppInfoError {
    /// A magic number we do not know (a newer Steam, or not appinfo).
    UnknownVersion,
    /// The header or the string table is broken.
    Malformed,
}

pub(crate) fn parse(data: &[u8]) -> Result<AppInfoFile, AppInfoError> {
    let mut header = Reader::new(data);
    let magic = header.u32().ok_or(AppInfoError::Malformed)?;
    let _universe = header.u32().ok_or(AppInfoError::Malformed)?;
    let (keys, records) = match magic {
        MAGIC_V28 => (Keys::Inline, &data[header.pos..]),
        MAGIC_V29 => {
            let table_at = header.u64().ok_or(AppInfoError::Malformed)?;
            let table_at = usize::try_from(table_at).map_err(|_| AppInfoError::Malformed)?;
            if table_at < header.pos || table_at > data.len() {
                return Err(AppInfoError::Malformed);
            }
            let strings = read_string_table(&data[table_at..]).ok_or(AppInfoError::Malformed)?;
            (Keys::Table(strings), &data[header.pos..table_at])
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
        match body
            .get(RECORD_HEADER..)
            .and_then(|kv| parse_record(kv, keys))
        {
            Some(tree) => {
                out.apps.entry(appid).or_insert_with(|| extract(&tree));
            }
            None => out.bad_records += 1,
        }
    }
    out
}

/// Takes what we need from one record's tree. The record holds one
/// top-level object (named `appinfo`); `common` and `ufs` are inside.
fn extract(tree: &Kv) -> AppInfo {
    let Some((_, top)) = tree.entries().first() else {
        return AppInfo::default();
    };
    let common = top.get("common");
    let ufs = top.get("ufs");
    AppInfo {
        name: common.and_then(|c| c.str_of("name")).map(str::to_owned),
        kind: common.and_then(|c| c.str_of("type")).map(str::to_owned),
        parent: common
            .and_then(|c| c.u64_of("parent"))
            .and_then(|p| u32::try_from(p).ok()),
        cloud: ufs.map(|u| {
            u.u64_of("quota").unwrap_or(0) > 0 || u.u64_of("maxnumfiles").unwrap_or(0) > 0
        }),
    }
}

fn read_string_table(data: &[u8]) -> Option<Vec<String>> {
    let mut r = Reader::new(data);
    let count = r.u32()? as usize;
    // Each string takes at least one byte, so a count above the bytes
    // left is a lie; refuse it before allocating anything.
    if count > data.len() {
        return None;
    }
    let mut strings = Vec::with_capacity(count);
    for _ in 0..count {
        strings.push(r.cstr()?);
    }
    Some(strings)
}

/// How keys are written: inline text (v28) or indexes (v29).
enum Keys {
    Inline,
    Table(Vec<String>),
}

fn parse_record(data: &[u8], keys: &Keys) -> Option<Kv> {
    let mut r = Reader::new(data);
    Some(Kv::Obj(parse_object(&mut r, keys, 0)?))
}

/// Reads pairs until the end byte of the current object.
fn parse_object(r: &mut Reader<'_>, keys: &Keys, depth: usize) -> Option<Vec<(String, Kv)>> {
    let mut pairs = Vec::new();
    loop {
        let kind = r.u8()?;
        if kind == 0x08 || kind == 0x0B {
            return Some(pairs);
        }
        let key = read_key(r, keys)?;
        let value = match kind {
            0x00 => {
                if depth + 1 > MAX_APPINFO_DEPTH {
                    return None;
                }
                Kv::Obj(parse_object(r, keys, depth + 1)?)
            }
            0x01 => Kv::Str(r.cstr()?),
            0x02 => Kv::Int(i64::from(i32::from_le_bytes(r.array()?))),
            // float, pointer, color: four bytes we do not use
            0x03 | 0x04 | 0x06 => {
                r.take(4)?;
                Kv::Other
            }
            0x05 => {
                r.skip_wide_string()?;
                Kv::Other
            }
            0x07 => i64::try_from(r.u64()?).map_or(Kv::Other, Kv::Int),
            0x0A => Kv::Int(i64::from_le_bytes(r.array()?)),
            _ => return None,
        };
        pairs.push((key, value));
    }
}

fn read_key(r: &mut Reader<'_>, keys: &Keys) -> Option<String> {
    match keys {
        Keys::Inline => r.cstr(),
        Keys::Table(strings) => strings.get(r.u32()? as usize).cloned(),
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

    /// A NUL-ended string, read lossily as UTF-8.
    fn cstr(&mut self) -> Option<String> {
        let rest = self.data.get(self.pos..)?;
        let len = rest.iter().position(|&b| b == 0)?;
        self.pos += len + 1;
        Some(String::from_utf8_lossy(&rest[..len]).into_owned())
    }

    /// A UTF-16 string ended by two zero bytes.
    fn skip_wide_string(&mut self) -> Option<()> {
        while self.array::<2>()? != [0, 0] {}
        Some(())
    }
}

/// Writes appinfo files for tests. Real appinfo files are never put into
/// the repository: they describe the owner's library.
#[cfg(test)]
pub(crate) mod writer {
    use super::{MAGIC_V28, MAGIC_V29, RECORD_HEADER};
    use crate::kv::Kv;

    /// One app: its id and a tree like `{"appinfo": {"common": {...}}}`.
    pub(crate) struct Record {
        pub(crate) appid: u32,
        pub(crate) tree: Kv,
    }

    /// A minimal app record: name and type in `common`.
    pub(crate) fn app(appid: u32, name: &str, kind: &str) -> Record {
        let common = Kv::Obj(vec![
            ("name".into(), Kv::Str(name.into())),
            ("type".into(), Kv::Str(kind.into())),
            ("gameid".into(), Kv::Int(i64::from(appid))),
        ]);
        Record {
            appid,
            tree: Kv::Obj(vec![(
                "appinfo".into(),
                Kv::Obj(vec![
                    ("appid".into(), Kv::Int(i64::from(appid))),
                    ("common".into(), common),
                ]),
            )]),
        }
    }

    /// Adds a `ufs` (Steam Cloud) section with this quota.
    pub(crate) fn with_cloud(mut record: Record, quota: i64) -> Record {
        if let Kv::Obj(top) = &mut record.tree
            && let Some((_, Kv::Obj(appinfo))) = top.first_mut()
        {
            appinfo.push((
                "ufs".into(),
                Kv::Obj(vec![("quota".into(), Kv::Int(quota))]),
            ));
        }
        record
    }

    /// Adds `common.parent`.
    pub(crate) fn with_parent(mut record: Record, parent: u32) -> Record {
        if let Kv::Obj(top) = &mut record.tree
            && let Some((_, Kv::Obj(appinfo))) = top.first_mut()
            && let Some((_, Kv::Obj(common))) = appinfo.iter_mut().find(|(k, _)| k == "common")
        {
            common.push(("parent".into(), Kv::Str(parent.to_string())));
        }
        record
    }

    pub(crate) fn file(version: u32, records: &[Record]) -> Vec<u8> {
        let mut strings: Vec<String> = Vec::new();
        let mut body = Vec::new();
        for record in records {
            let mut kv = Vec::new();
            write_object(&mut kv, record.tree.entries(), version, &mut strings);
            body.extend(record.appid.to_le_bytes());
            body.extend(((RECORD_HEADER + kv.len()) as u32).to_le_bytes());
            body.extend([0u8; RECORD_HEADER]);
            body.extend(kv);
        }
        body.extend(0u32.to_le_bytes());

        let mut out = Vec::new();
        let magic = if version == 29 { MAGIC_V29 } else { MAGIC_V28 };
        out.extend(magic.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        if version == 29 {
            let table_at = (16 + body.len()) as u64;
            out.extend(table_at.to_le_bytes());
            out.extend(body);
            out.extend((strings.len() as u32).to_le_bytes());
            for s in &strings {
                out.extend(s.as_bytes());
                out.push(0);
            }
        } else {
            out.extend(body);
        }
        out
    }

    fn write_object(
        out: &mut Vec<u8>,
        pairs: &[(String, Kv)],
        version: u32,
        strings: &mut Vec<String>,
    ) {
        for (key, value) in pairs {
            let kind: u8 = match value {
                Kv::Obj(_) => 0x00,
                Kv::Str(_) => 0x01,
                Kv::Int(_) => 0x0A,
                Kv::Other => 0x03,
            };
            out.push(kind);
            write_key(out, key, version, strings);
            match value {
                Kv::Obj(children) => write_object(out, children, version, strings),
                Kv::Str(s) => {
                    out.extend(s.as_bytes());
                    out.push(0);
                }
                Kv::Int(n) => out.extend(n.to_le_bytes()),
                Kv::Other => out.extend(0f32.to_le_bytes()),
            }
        }
        out.push(0x08);
    }

    fn write_key(out: &mut Vec<u8>, key: &str, version: u32, strings: &mut Vec<String>) {
        if version == 29 {
            let index = match strings.iter().position(|s| s == key) {
                Some(i) => i,
                None => {
                    strings.push(key.to_owned());
                    strings.len() - 1
                }
            };
            out.extend((index as u32).to_le_bytes());
        } else {
            out.extend(key.as_bytes());
            out.push(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::writer::{app, file, with_cloud, with_parent};
    use super::*;

    fn sample() -> Vec<writer::Record> {
        vec![
            with_cloud(app(10, "Game Ten", "Game"), 1_000_000),
            app(20, "A Tool", "Tool"),
            with_parent(app(30, "Some DLC", "DLC"), 10),
        ]
    }

    #[test]
    fn reads_both_versions_the_same() {
        for version in [28, 29] {
            let parsed = parse(&file(version, &sample())).unwrap();
            assert_eq!(parsed.apps.len(), 3, "v{version}");
            assert_eq!(parsed.bad_records, 0);
            assert!(!parsed.truncated);
            let ten = &parsed.apps[&10];
            assert_eq!(ten.name.as_deref(), Some("Game Ten"));
            assert_eq!(ten.kind.as_deref(), Some("Game"));
            assert_eq!(ten.cloud, Some(true));
            assert_eq!(parsed.apps[&20].cloud, None);
            assert_eq!(parsed.apps[&30].parent, Some(10));
        }
    }

    #[test]
    fn unknown_magic_and_short_files_are_refused() {
        let mut data = file(29, &sample());
        data[0] = 0x30;
        assert_eq!(parse(&data).err(), Some(AppInfoError::UnknownVersion));
        assert_eq!(parse(&[0x29, 0x44]).err(), Some(AppInfoError::Malformed));
        assert_eq!(parse(&[]).err(), Some(AppInfoError::Malformed));
    }

    #[test]
    fn a_bad_string_table_offset_is_refused() {
        let mut data = file(29, &sample());
        data[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert_eq!(parse(&data).err(), Some(AppInfoError::Malformed));
        let mut data = file(29, &sample());
        data[8..16].copy_from_slice(&3u64.to_le_bytes());
        assert_eq!(parse(&data).err(), Some(AppInfoError::Malformed));
    }

    #[test]
    fn a_cut_off_file_keeps_the_records_before_the_cut() {
        let data = file(28, &sample());
        let cut = &data[..data.len() - 20];
        let parsed = parse(cut).unwrap();
        assert!(parsed.truncated);
        assert_eq!(
            parsed.apps.keys().copied().collect::<Vec<_>>(),
            vec![10, 20]
        );
    }

    #[test]
    fn a_broken_record_is_skipped_alone() {
        let mut data = file(28, &sample());
        // The first record's first type byte sits after the file header
        // (8), the record's id and size (8) and its header.
        data[8 + 8 + RECORD_HEADER] = 0x42;
        let parsed = parse(&data).unwrap();
        assert_eq!(parsed.bad_records, 1);
        assert_eq!(
            parsed.apps.keys().copied().collect::<Vec<_>>(),
            vec![20, 30]
        );
    }

    #[test]
    fn deep_nesting_in_a_record_is_refused() {
        let mut deep = Kv::Str("x".into());
        for _ in 0..(MAX_APPINFO_DEPTH + 5) {
            deep = Kv::Obj(vec![("k".into(), deep)]);
        }
        let records = [writer::Record {
            appid: 5,
            tree: deep,
        }];
        let parsed = parse(&file(29, &records)).unwrap();
        assert_eq!(parsed.bad_records, 1);
    }

    #[test]
    fn garbage_never_panics() {
        // A cheap fuzz: every prefix of a valid file, and every single
        // byte flipped, must give an answer (good or bad), not a panic.
        for version in [28, 29] {
            let data = file(version, &sample());
            for end in 0..data.len() {
                let _ = parse(&data[..end]);
            }
            for i in 0..data.len() {
                let mut bad = data.clone();
                bad[i] ^= 0xFF;
                let _ = parse(&bad);
            }
        }
    }
}
