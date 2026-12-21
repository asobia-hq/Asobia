//! A Windows program's resources (PE/COFF), read without loading it: the
//! version strings (`ProductName`, `FileDescription`) and the pictures of
//! its icon. The same reader works on any OS (games for Windows run on
//! Linux too).
//!
//! ```text
//! DOS header "MZ" ── e_lfanew ──> "PE\0\0", COFF header, optional header
//!   data directory 2: the resource table's RVA ──> its section (raw bytes)
//! resource tree: type ──> name ──> language ──> data entry (RVA, size)
//!   RT_VERSION (16)    VS_VERSIONINFO ──> StringFileInfo ──> table ──> strings
//!   RT_GROUP_ICON (14) the first group: entries (size, colours, RT_ICON id)
//!   RT_ICON (3)        one picture: PNG, or a DIB with its mask
//! ```
//!
//! Only the resource section is read, at most [`MAX_RESOURCE_BYTES`] of it;
//! a data entry outside what was read is left out. Every count, offset and
//! length is checked before it is used, and the tree is read three levels
//! deep, never by following offsets further, so a crafted file cannot make
//! it loop.

use std::io::{Read, Seek, SeekFrom};

/// The most bytes of the resource section read (game programs keep a few
/// hundred kilobytes there; a bigger section is read only this far).
pub const MAX_RESOURCE_BYTES: u64 = 32 * 1024 * 1024;
/// The most bytes of one icon picture or of the version info.
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;
/// The most entries of one directory of the resource tree that are read.
const MAX_DIR_ENTRIES: usize = 4096;
/// The most sections a program may have (the PE format allows 96).
const MAX_SECTIONS: usize = 96;
/// How many of a group's pictures are offered to the decoder, best first.
const MAX_ICON_CANDIDATES: usize = 4;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;

/// What the program's resources say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resources {
    pub product_name: Option<String>,
    pub file_description: Option<String>,
    /// The first icon group's pictures (`RT_ICON` data), the best first:
    /// the largest, then the most colours.
    pub icon: Option<Vec<Vec<u8>>>,
}

/// Reads the resources of a program; `None` when it is not a Windows
/// program. A program without resources (or with damaged ones) gives
/// empty [`Resources`].
pub fn read<R: Read + Seek>(file: &mut R) -> Option<Resources> {
    let dos = read_at(file, 0, 64)?;
    if dos.get(..2)? != b"MZ" {
        return None;
    }
    let pe_at = u64::from(u32_at(&dos, 0x3C)?);
    let head = read_at(file, pe_at, 24)?;
    if head.get(..4)? != b"PE\0\0" {
        return None;
    }
    let sections = usize::from(u16_at(&head, 6)?);
    let optional_size = usize::from(u16_at(&head, 20)?);
    if sections == 0 || sections > MAX_SECTIONS || optional_size > 4096 {
        return None;
    }
    let rest = read_at(file, pe_at + 24, optional_size + sections * 40)?;
    let optional = rest.get(..optional_size)?;
    // The data directories: after 96 bytes (PE32) or 112 (PE32+).
    let directories_at = match u16_at(optional, 0)? {
        0x10B => 96,
        0x20B => 112,
        _ => return None,
    };
    let count = u32_at(optional, directories_at - 4)? as usize;
    if count <= 2 {
        return Some(Resources::default());
    }
    let resource_rva = u32_at(optional, directories_at + 16)?;
    if resource_rva == 0 {
        return Some(Resources::default());
    }
    let table = rest.get(optional_size..)?;
    let section = (0..sections).find_map(|i| {
        let s = table.get(i * 40..i * 40 + 40)?;
        let virtual_size = u32_at(s, 8)?;
        let address = u32_at(s, 12)?;
        let raw_size = u32_at(s, 16)?;
        let raw_at = u32_at(s, 20)?;
        let span = virtual_size.max(raw_size);
        (resource_rva >= address && resource_rva < address.checked_add(span)?)
            .then_some((address, raw_size, raw_at))
    });
    let Some((address, raw_size, raw_at)) = section else {
        return Some(Resources::default());
    };
    let wanted = u64::from(raw_size).min(MAX_RESOURCE_BYTES);
    let Some(bytes) = read_upto(file, u64::from(raw_at), wanted) else {
        return Some(Resources::default());
    };
    let tree = Tree {
        bytes: &bytes,
        section_rva: address,
        root: (resource_rva - address) as usize,
    };
    let mut out = Resources::default();
    if let Some(info) = tree.first_of(RT_VERSION) {
        let strings = version_strings(info);
        out.product_name = strings.product_name;
        out.file_description = strings.file_description;
    }
    out.icon = tree.icon_pictures().filter(|p| !p.is_empty());
    Some(out)
}

/// Up to `len` bytes at `at`; `None` when fewer are there.
fn read_at<R: Read + Seek>(file: &mut R, at: u64, len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0; len];
    file.seek(SeekFrom::Start(at)).ok()?;
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

/// Up to `len` bytes at `at`, fewer when the file ends first.
fn read_upto<R: Read + Seek>(file: &mut R, at: u64, len: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut buf = Vec::new();
    file.take(len).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// The resource tree in the bytes read of its section.
struct Tree<'a> {
    bytes: &'a [u8],
    /// The section's RVA: data entries name their data by RVA.
    section_rva: u32,
    /// Where the root directory starts in `bytes`.
    root: usize,
}

/// One entry of a directory: its id (`None` for a named one) and where it
/// points (a subdirectory, or a data entry), relative to the root.
struct Entry {
    id: Option<u32>,
    target: u32,
}

const SUBDIRECTORY: u32 = 0x8000_0000;

impl<'a> Tree<'a> {
    /// The entries of the directory at `at` (relative to the root), named
    /// ones first as they are stored.
    fn entries(&self, at: usize) -> Vec<Entry> {
        let Some(dir) = self.root.checked_add(at) else {
            return Vec::new();
        };
        let (Some(named), Some(ids)) = (u16_at(self.bytes, dir + 12), u16_at(self.bytes, dir + 14))
        else {
            return Vec::new();
        };
        let total = (usize::from(named) + usize::from(ids)).min(MAX_DIR_ENTRIES);
        (0..total)
            .map_while(|i| {
                let e = dir + 16 + i * 8;
                let name = u32_at(self.bytes, e)?;
                let target = u32_at(self.bytes, e + 4)?;
                Some(Entry {
                    id: (name & SUBDIRECTORY == 0).then_some(name),
                    target,
                })
            })
            .collect()
    }

    /// The data of a data entry at `at` (relative to the root).
    fn data(&self, at: u32) -> Option<&'a [u8]> {
        let entry = self.root.checked_add(at as usize)?;
        let rva = u32_at(self.bytes, entry)?;
        let size = u32_at(self.bytes, entry + 4)? as usize;
        if size > MAX_ENTRY_BYTES {
            return None;
        }
        let start = rva.checked_sub(self.section_rva)? as usize;
        self.bytes.get(start..start.checked_add(size)?)
    }

    /// Follows a name-level entry to its first language's data.
    fn first_language(&self, name: &Entry) -> Option<&'a [u8]> {
        if name.target & SUBDIRECTORY == 0 {
            return None;
        }
        let languages = self.entries((name.target & !SUBDIRECTORY) as usize);
        let first = languages.first()?;
        if first.target & SUBDIRECTORY != 0 {
            return None;
        }
        self.data(first.target)
    }

    /// The names (second level) under the resource type `kind`.
    fn names_of(&self, kind: u32) -> Vec<Entry> {
        let root = self.entries(0);
        match root
            .iter()
            .find(|e| e.id == Some(kind) && e.target & SUBDIRECTORY != 0)
        {
            Some(t) => self.entries((t.target & !SUBDIRECTORY) as usize),
            None => Vec::new(),
        }
    }

    /// The data of the first resource of type `kind`.
    fn first_of(&self, kind: u32) -> Option<&'a [u8]> {
        self.names_of(kind)
            .iter()
            .find_map(|name| self.first_language(name))
    }

    /// The first icon group's pictures, the best first (see [`Resources`]).
    fn icon_pictures(&self) -> Option<Vec<Vec<u8>>> {
        let group = self.first_of(RT_GROUP_ICON)?;
        // GRPICONDIR: reserved, type 1, count; then 14-byte entries.
        if u16_at(group, 2)? != 1 {
            return None;
        }
        let count = usize::from(u16_at(group, 4)?);
        let mut entries: Vec<(u32, u16, u16)> = (0..count.min(256))
            .map_while(|i| {
                let e = group.get(6 + i * 14..6 + i * 14 + 14)?;
                let side = |b: u8| if b == 0 { 256 } else { u32::from(b) };
                let area = side(e[0]) * side(e[1]);
                let bits = u16::from_le_bytes([e[6], e[7]]);
                let id = u16::from_le_bytes([e[12], e[13]]);
                Some((area, bits, id))
            })
            .collect();
        entries.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let icons = self.names_of(RT_ICON);
        let pictures = entries
            .iter()
            .filter_map(|&(_, _, id)| {
                let name = icons.iter().find(|n| n.id == Some(u32::from(id)))?;
                self.first_language(name).map(<[u8]>::to_vec)
            })
            .take(MAX_ICON_CANDIDATES)
            .collect();
        Some(pictures)
    }
}

/// `ProductName` and `FileDescription` of a version info.
#[derive(Debug, Default)]
struct VersionStrings {
    product_name: Option<String>,
    file_description: Option<String>,
}

/// One node of a version info: `wLength`, `wValueLength`, `wType`, the
/// key (UTF-16, NUL-ended), padding to 4 bytes, the value, padding, then
/// the children up to `wLength`.
struct Node<'a> {
    key: String,
    /// The value's bytes up to the node's end (text values stop at a NUL).
    value: &'a [u8],
    value_len: usize,
    children: &'a [u8],
}

/// The node at the start of `b`, and the length it takes (aligned).
fn node(b: &[u8]) -> Option<(Node<'_>, usize)> {
    let len = usize::from(u16_at(b, 0)?);
    if len < 6 {
        return None;
    }
    let b = b.get(..len)?;
    let value_len = usize::from(u16_at(b, 2)?);
    let text = u16_at(b, 4)? == 1;
    let mut at = 6;
    let mut key = Vec::new();
    loop {
        let unit = u16_at(b, at)?;
        at += 2;
        if unit == 0 {
            break;
        }
        key.push(unit);
        if key.len() > 64 {
            return None;
        }
    }
    let value_at = align4(at);
    let value_bytes = if text { value_len * 2 } else { value_len };
    let value = b.get(value_at.min(len)..).unwrap_or(&[]);
    let children_at = align4(value_at + value_bytes).min(len);
    Some((
        Node {
            key: String::from_utf16(&key).ok()?,
            value,
            value_len,
            children: b.get(children_at..).unwrap_or(&[]),
        },
        align4(len),
    ))
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// The nodes one after another in `b`.
fn nodes(mut b: &[u8]) -> Vec<Node<'_>> {
    let mut out = Vec::new();
    while out.len() < 256 {
        let Some((n, used)) = node(b) else { break };
        out.push(n);
        let Some(rest) = b.get(used..) else { break };
        b = rest;
    }
    out
}

fn version_strings(info: &[u8]) -> VersionStrings {
    let mut out = VersionStrings::default();
    let Some((root, _)) = node(info) else {
        return out;
    };
    if root.key != "VS_VERSION_INFO" {
        return out;
    }
    let Some(file_info) = nodes(root.children)
        .into_iter()
        .find(|n| n.key == "StringFileInfo")
    else {
        return out;
    };
    let mut tables = nodes(file_info.children);
    // English (0409) first, then the language-neutral one, then the rest.
    tables.sort_by_key(|t| match t.key.get(..4) {
        Some(lang) if lang.eq_ignore_ascii_case("0409") => 0,
        Some("0000") => 1,
        _ => 2,
    });
    for table in &tables {
        for string in nodes(table.children) {
            let value = text_value(&string);
            let slot = match string.key.as_str() {
                "ProductName" => &mut out.product_name,
                "FileDescription" => &mut out.file_description,
                _ => continue,
            };
            if slot.is_none() && value.as_deref().is_some_and(|v| !v.trim().is_empty()) {
                *slot = value;
            }
        }
    }
    out
}

/// A string node's text: UTF-16 up to its NUL, the node's end or 512
/// characters. (Some programs give `wValueLength` in bytes, not in
/// characters; the NUL ends the text either way.)
fn text_value(n: &Node<'_>) -> Option<String> {
    if n.value_len == 0 {
        return None;
    }
    let units: Vec<u16> = n
        .value
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&u| u != 0)
        .take(512)
        .collect();
    String::from_utf16(&units).ok()
}
