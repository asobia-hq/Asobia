//! Writes appinfo files for tests. Real appinfo files are never put into
//! the repository: they describe the owner's library.
//!
//! The parser is also checked against hand-written bytes (`tests.rs`), so
//! a mistake shared by this writer and the parser does not hide.

use super::{MAGIC_V28, MAGIC_V29, RECORD_HEADER};

/// A binary KeyValues value, with the types the parser must handle.
#[derive(Debug, Clone)]
pub(crate) enum Node {
    Obj(Vec<(String, Node)>),
    Str(String),
    /// Type `0x02`.
    I32(i32),
    /// Type `0x07`.
    U64(u64),
    /// Type `0x0A`.
    I64(i64),
    /// Type `0x03`, a value the parser skips.
    Float,
}

/// One app: its id and a tree like `{"appinfo": {"common": {...}}}`.
pub(crate) struct Record {
    pub(crate) appid: u32,
    pub(crate) tree: Node,
}

fn obj(pairs: Vec<(&str, Node)>) -> Node {
    Node::Obj(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// A minimal app record: name and type in `common`.
pub(crate) fn app(appid: u32, name: &str, kind: &str) -> Record {
    let common = obj(vec![
        ("name", Node::Str(name.into())),
        ("type", Node::Str(kind.into())),
        ("gameid", Node::I64(i64::from(appid))),
        ("ratio", Node::Float),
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
pub(crate) fn with_ufs(mut record: Record, quota: Node, max_files: Node) -> Record {
    if let Some(children) = appinfo_children(&mut record) {
        children.push((
            "ufs".into(),
            obj(vec![("quota", quota), ("maxnumfiles", max_files)]),
        ));
    }
    record
}

/// Adds a `ufs` section with this quota and no file count.
pub(crate) fn with_cloud(record: Record, quota: i32) -> Record {
    with_ufs(record, Node::I32(quota), Node::I32(0))
}

/// Adds `common.parent`.
pub(crate) fn with_parent(mut record: Record, parent: Node) -> Record {
    if let Some(children) = appinfo_children(&mut record)
        && let Some((_, Node::Obj(common))) = children.iter_mut().find(|(k, _)| k == "common")
    {
        common.push(("parent".into(), parent));
    }
    record
}

pub(crate) fn file(version: u32, records: &[Record]) -> Vec<u8> {
    let mut strings: Vec<String> = Vec::new();
    let mut body = Vec::new();
    for record in records {
        let mut kv = Vec::new();
        if let Node::Obj(pairs) = &record.tree {
            write_object(&mut kv, pairs, version, &mut strings);
        }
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
    pairs: &[(String, Node)],
    version: u32,
    strings: &mut Vec<String>,
) {
    for (key, value) in pairs {
        let kind: u8 = match value {
            Node::Obj(_) => 0x00,
            Node::Str(_) => 0x01,
            Node::I32(_) => 0x02,
            Node::Float => 0x03,
            Node::U64(_) => 0x07,
            Node::I64(_) => 0x0A,
        };
        out.push(kind);
        write_key(out, key, version, strings);
        match value {
            Node::Obj(children) => write_object(out, children, version, strings),
            Node::Str(s) => {
                out.extend(s.as_bytes());
                out.push(0);
            }
            Node::I32(n) => out.extend(n.to_le_bytes()),
            Node::Float => out.extend(0f32.to_le_bytes()),
            Node::U64(n) => out.extend(n.to_le_bytes()),
            Node::I64(n) => out.extend(n.to_le_bytes()),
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
