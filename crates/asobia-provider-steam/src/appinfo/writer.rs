//! Writes appinfo files for tests: the single file of versions 40 and 41,
//! and version 42 shards. Real appinfo files are never put into the
//! repository: they describe the owner's library.
//!
//! The parser is also checked against hand-written bytes (`tests.rs`,
//! `shard/tests.rs`), so a mistake shared by this writer and the parser
//! does not hide.

use super::crc32::crc32;
use super::shard::{MAGIC_V42, MAX_SHARDS};
use super::{MAGIC_V40, MAGIC_V41, RECORD_HEADER};

/// A binary KeyValues value, with the types the parser must handle.
#[derive(Debug, Clone)]
pub enum Node {
    Obj(Vec<(String, Node)>),
    Str(String),
    /// Type `0x02`.
    I32(i32),
    /// Type `0x07`.
    U64(u64),
    /// Type `0x0A`.
    I64(i64),
    /// Type `0x03`: skipped by the parser, but where a percent of the logo's box is read.
    Float(f32),
}

/// One app: its id and a tree like `{"appinfo": {"common": {...}}}`.
pub struct Record {
    pub appid: u32,
    pub tree: Node,
}

fn obj(pairs: Vec<(&str, Node)>) -> Node {
    Node::Obj(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// A minimal app record: name and type in `common`.
pub fn app(appid: u32, name: &str, kind: &str) -> Record {
    let common = obj(vec![
        ("name", Node::Str(name.into())),
        ("type", Node::Str(kind.into())),
        ("gameid", Node::I64(i64::from(appid))),
        ("ratio", Node::Float(1.5)),
    ]);
    Record {
        appid,
        tree: obj(vec![(
            "appinfo",
            obj(vec![("appid", Node::I32(appid as i32)), ("common", common)]),
        )]),
    }
}

fn appinfo_children(record: &mut Record) -> Option<&mut Vec<(String, Node)>> {
    match &mut record.tree {
        Node::Obj(top) => match top.first_mut() {
            Some((_, Node::Obj(children))) => Some(children),
            _ => None,
        },
        _ => None,
    }
}

/// Adds a `ufs` (Steam Cloud) section.
pub fn with_ufs(mut record: Record, quota: Node, max_files: Node) -> Record {
    if let Some(children) = appinfo_children(&mut record) {
        children.push((
            "ufs".into(),
            obj(vec![("quota", quota), ("maxnumfiles", max_files)]),
        ));
    }
    record
}

/// Adds a `ufs` section as given (its quota, file count, `savefiles`,
/// `rootoverrides`).
pub fn with_ufs_tree(mut record: Record, ufs: Vec<(&str, Node)>) -> Record {
    if let Some(children) = appinfo_children(&mut record) {
        children.push(("ufs".into(), obj(ufs)));
    }
    record
}

/// An object from pairs, for trees in tests.
pub fn tree(pairs: Vec<(&str, Node)>) -> Node {
    obj(pairs)
}

/// Adds a `ufs` section with this quota and no file count.
pub fn with_cloud(record: Record, quota: i32) -> Record {
    with_ufs(record, Node::I32(quota), Node::I32(0))
}

/// Adds `common.parent`.
pub fn with_parent(mut record: Record, parent: Node) -> Record {
    if let Some(children) = appinfo_children(&mut record)
        && let Some((_, Node::Obj(common))) = children.iter_mut().find(|(k, _)| k == "common")
    {
        common.push(("parent".into(), parent));
    }
    record
}

/// Adds these pairs to `common`.
pub fn with_common(mut record: Record, pairs: Vec<(&str, Node)>) -> Record {
    if let Some(children) = appinfo_children(&mut record)
        && let Some((_, Node::Obj(common))) = children.iter_mut().find(|(k, _)| k == "common")
    {
        common.extend(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)));
    }
    record
}

/// Adds a section beside `common` (`config`, `extended`).
pub fn with_section(mut record: Record, name: &str, section: Node) -> Record {
    if let Some(children) = appinfo_children(&mut record) {
        children.push((name.to_owned(), section));
    }
    record
}

/// Adds `common.category` with these `category_<n>` ids set (as Steam
/// writes them: the text "1").
pub fn with_categories(mut record: Record, ids: &[u32]) -> Record {
    if let Some(children) = appinfo_children(&mut record)
        && let Some((_, Node::Obj(common))) = children.iter_mut().find(|(k, _)| k == "common")
    {
        let pairs = ids
            .iter()
            .map(|id| (format!("category_{id}"), Node::Str("1".into())))
            .collect();
        common.push(("category".into(), Node::Obj(pairs)));
    }
    record
}

/// The single file, version 40 (inline keys) or 41 (string table). Any
/// other version is written as 40.
pub fn file(version: u32, records: &[Record]) -> Vec<u8> {
    let indexed = version == 41;
    let mut strings: Vec<String> = Vec::new();
    let mut body = Vec::new();
    for record in records {
        let kv = key_values(record, indexed, &mut strings);
        body.extend(record.appid.to_le_bytes());
        body.extend(((RECORD_HEADER + kv.len()) as u32).to_le_bytes());
        body.extend([0u8; RECORD_HEADER]);
        body.extend(kv);
    }
    body.extend(0u32.to_le_bytes());

    let mut out = Vec::new();
    let magic = if indexed { MAGIC_V41 } else { MAGIC_V40 };
    out.extend(magic.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    if indexed {
        let table_at = (16 + body.len()) as u64;
        out.extend(table_at.to_le_bytes());
        out.extend(body);
        out.extend((strings.len() as u32).to_le_bytes());
        out.extend(string_table(&strings));
    } else {
        out.extend(body);
    }
    out
}

/// The shard an app belongs to: the low byte of the MurmurHash3
/// finalizer of its id (from the SteamAppInfo README).
pub fn shard_of(appid: u32) -> u32 {
    let mut h = appid;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    h = h.wrapping_mul(0xC2B2_AE35);
    h ^= h >> 16;
    h & 0xFF
}

/// The file name of a shard: `appinfo_0a.vdf`.
pub fn shard_name(index: u32) -> String {
    format!("appinfo_{index:02x}.vdf")
}

/// All 256 v42 shards for these records, each app in its own shard, as
/// (file name, bytes). Shards without apps are written too, as Steam
/// does.
pub fn shards(records: &[Record]) -> Vec<(String, Vec<u8>)> {
    (0..MAX_SHARDS)
        .map(|index| {
            let mine: Vec<&Record> = records
                .iter()
                .filter(|r| shard_of(r.appid) == index)
                .collect();
            (shard_name(index), shard(index, &mine))
        })
        .collect()
}

/// One v42 shard of a set of 256 holding these records, whatever shard
/// they belong to.
pub fn shard(index: u32, records: &[&Record]) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut index_bytes = Vec::new();
    let mut data = Vec::new();
    for record in records {
        let kv = key_values(record, true, &mut strings);
        let summary = summary(record);
        index_bytes.extend(record.appid.to_le_bytes());
        index_bytes.extend((data.len() as u32).to_le_bytes());
        index_bytes.extend(((20 + kv.len()) as u32).to_le_bytes());
        index_bytes.extend((summary.len() as u32).to_le_bytes());
        index_bytes.extend(summary);
        data.extend([0xCC; 20]); // sha1 of the binary KeyValues
        data.extend(kv);
    }
    let table = string_table(&strings);
    shard_from_parts(
        index,
        records.len() as u32,
        &index_bytes,
        strings.len() as u32,
        &table,
        &data,
    )
}

/// A v42 shard from its parts, with both checksums computed: for tests
/// that need an index, a table or data the writer would not make.
pub fn shard_from_parts(
    index: u32,
    app_count: u32,
    index_bytes: &[u8],
    string_count: u32,
    table: &[u8],
    data: &[u8],
) -> Vec<u8> {
    let mut checked = index_bytes.to_vec();
    checked.extend(table);
    let fields = [
        MAGIC_V42,
        1, // universe
        index,
        MAX_SHARDS,
        app_count,
        index_bytes.len() as u32,
        string_count,
        table.len() as u32,
        data.len() as u32,
        crc32(&checked),
    ];
    let mut out: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
    out.extend(crc32(&out).to_le_bytes());
    out.extend(checked);
    out.extend(data);
    out
}

/// The summary of an index entry, as the README describes it, with
/// plausible values: the parser skips it by its size.
fn summary(record: &Record) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(7u32.to_le_bytes()); // change number
    out.extend(1_700_000_000u32.to_le_bytes()); // last update
    out.extend(0x1122_3344_5566_7788u64.to_le_bytes()); // token
    out.push(0); // prerelease
    out.extend([0xAA; 20]); // sha1 of the text form
    out.extend(1u32.to_le_bytes()); // type flag: game
    out.extend(0u32.to_le_bytes()); // parent
    out.push(0); // exfgls
    out.extend(1u32.to_le_bytes()); // one DLC id follows
    out.extend(record.appid.wrapping_add(1).to_le_bytes());
    out.extend(1i32.to_le_bytes()); // release state
    out.extend(0i32.to_le_bytes()); // release state override
    out.extend(0i32.to_le_bytes()); // release state in China
    out.push(0); // override inverse
    out.extend(b"\0"); // override countries
    out
}

fn key_values(record: &Record, indexed: bool, strings: &mut Vec<String>) -> Vec<u8> {
    let mut kv = Vec::new();
    if let Node::Obj(pairs) = &record.tree {
        write_object(&mut kv, pairs, indexed, strings);
    }
    kv
}

fn string_table(strings: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for s in strings {
        out.extend(s.as_bytes());
        out.push(0);
    }
    out
}

fn write_object(
    out: &mut Vec<u8>,
    pairs: &[(String, Node)],
    indexed: bool,
    strings: &mut Vec<String>,
) {
    for (key, value) in pairs {
        let kind: u8 = match value {
            Node::Obj(_) => 0x00,
            Node::Str(_) => 0x01,
            Node::I32(_) => 0x02,
            Node::Float(_) => 0x03,
            Node::U64(_) => 0x07,
            Node::I64(_) => 0x0A,
        };
        out.push(kind);
        write_key(out, key, indexed, strings);
        match value {
            Node::Obj(children) => write_object(out, children, indexed, strings),
            Node::Str(s) => {
                out.extend(s.as_bytes());
                out.push(0);
            }
            Node::I32(n) => out.extend(n.to_le_bytes()),
            Node::Float(value) => out.extend(value.to_le_bytes()),
            Node::U64(n) => out.extend(n.to_le_bytes()),
            Node::I64(n) => out.extend(n.to_le_bytes()),
        }
    }
    out.push(0x08);
}

fn write_key(out: &mut Vec<u8>, key: &str, indexed: bool, strings: &mut Vec<String>) {
    if indexed {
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
