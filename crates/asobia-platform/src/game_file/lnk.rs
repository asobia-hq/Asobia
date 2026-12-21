//! A shell link (`.lnk`), as [MS-SHLLINK] lays it out, read without the
//! shell: the file is untrusted, and the shell's own resolver would look
//! for a moved target (on network shares too) and could start programs of
//! shell extensions.
//!
//! ```text
//! header (76 bytes: size, CLSID, flags, ...)
//! [LinkTargetIDList]  u16 size + shell item ids     skipped
//! [LinkInfo]          local base path + suffix      the target
//! [StringData]        name, relative path, working folder, arguments, icon
//! [ExtraData]         blocks; EnvironmentVariableDataBlock: a target with %VARS%
//! ```
//!
//! Where the target comes from, first found wins: the LinkInfo's local path
//! (Unicode when given), the environment block's target with its variables
//! expanded, the relative path from the shortcut's own folder. A link with
//! only a shell item list (or an installer's "advertised" link, which names
//! a component instead of a file) has none that this reads.
//!
//! [MS-SHLLINK]: https://learn.microsoft.com/openspecs/windows_protocols/ms-shllink

/// The shell link's class id, as it is stored.
const LINK_CLSID: [u8; 16] = [
    0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46,
];
const HEADER_SIZE: usize = 0x4C;

const HAS_ID_LIST: u32 = 1 << 0;
const HAS_LINK_INFO: u32 = 1 << 1;
const HAS_NAME: u32 = 1 << 2;
const HAS_RELATIVE_PATH: u32 = 1 << 3;
const HAS_WORKING_DIR: u32 = 1 << 4;
const HAS_ARGUMENTS: u32 = 1 << 5;
const HAS_ICON_LOCATION: u32 = 1 << 6;
const IS_UNICODE: u32 = 1 << 7;
const FORCE_NO_LINK_INFO: u32 = 1 << 8;

/// LinkInfo flag: a volume id and a local base path are there.
const VOLUME_AND_LOCAL_PATH: u32 = 1;

const ENVIRONMENT_BLOCK: u32 = 0xA000_0001;
const ENVIRONMENT_BLOCK_SIZE: usize = 0x314;

/// The most characters of one string the file may give (Windows paths and
/// command lines stay far below).
const MAX_STRING_CHARS: usize = 32 * 1024;

/// What a shortcut says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    /// The LinkInfo's local path: base and suffix joined.
    pub local_path: Option<String>,
    /// The environment block's target, variables not expanded.
    pub environment_target: Option<String>,
    pub relative_path: Option<String>,
    pub working_dir: Option<String>,
    pub arguments: Option<String>,
}

impl Link {
    /// The target, absolute: see the module docs for the order. `folder`
    /// is the shortcut's own folder (for a relative path).
    pub fn target(&self, folder: Option<&str>) -> Option<String> {
        if let Some(path) = self.local_path.as_ref().filter(|p| !p.is_empty()) {
            return Some(path.clone());
        }
        if let Some(path) = self.environment_target.as_deref() {
            let expanded = expand_variables(path);
            if !expanded.contains('%') && !expanded.is_empty() {
                return Some(expanded);
            }
        }
        let relative = self.relative_path.as_deref()?;
        let folder = folder?;
        let joined = std::path::Path::new(folder).join(relative);
        // `..` parts are resolved by text: the target is then looked at
        // under the host's rules like any other path.
        let mut parts: Vec<String> = Vec::new();
        for part in joined.to_str()?.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => {
                    if parts.len() > 1 {
                        parts.pop();
                    }
                }
                p => parts.push(p.to_owned()),
            }
        }
        let separator = if folder.contains('\\') { "\\" } else { "/" };
        let lead = if folder.starts_with('/') { "/" } else { "" };
        Some(format!("{lead}{}", parts.join(separator)))
    }
}

/// `%NAME%` replaced with the variable's value; a variable that is not
/// set stays as it is (the caller then knows the path is not complete).
pub fn expand_variables(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let name_end = after
            .find('%')
            .filter(|&end| end > 0 && after[..end].bytes().all(is_variable_byte));
        match name_end {
            Some(end) => {
                let name = &after[..end];
                match std::env::var(name) {
                    Ok(value) => out.push_str(&value),
                    Err(_) => {
                        out.push('%');
                        out.push_str(name);
                        out.push('%');
                    }
                }
                rest = &after[end + 1..];
            }
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// A byte of a variable's name: `ProgramFiles(x86)`, `LOCALAPPDATA`.
fn is_variable_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'(' | b')')
}

/// Reads a shortcut; `None` when it is not one (or is damaged).
pub fn parse(bytes: &[u8]) -> Option<Link> {
    let r = Reader(bytes);
    if r.u32(0)? as usize != HEADER_SIZE || r.slice(4, 16)? != LINK_CLSID {
        return None;
    }
    let flags = r.u32(20)?;
    let unicode = flags & IS_UNICODE != 0;
    let mut at = HEADER_SIZE;
    if flags & HAS_ID_LIST != 0 {
        at = at.checked_add(2 + usize::from(r.u16(at)?))?;
    }
    let mut link = Link::default();
    if flags & HAS_LINK_INFO != 0 {
        let size = r.u32(at)? as usize;
        let info = r.slice(at, size)?;
        if flags & FORCE_NO_LINK_INFO == 0 {
            link.local_path = link_info_path(info);
        }
        at = at.checked_add(size)?;
    }
    let mut string = |present: u32| -> Option<Option<String>> {
        if flags & present == 0 {
            return Some(None);
        }
        let count = usize::from(r.u16(at)?);
        if count > MAX_STRING_CHARS {
            return None;
        }
        let bytes = if unicode { count * 2 } else { count };
        let raw = r.slice(at + 2, bytes)?;
        at += 2 + bytes;
        Some(Some(if unicode { utf16(raw)? } else { ansi(raw)? }))
    };
    let _name = string(HAS_NAME)?;
    link.relative_path = string(HAS_RELATIVE_PATH)?;
    link.working_dir = string(HAS_WORKING_DIR)?;
    link.arguments = string(HAS_ARGUMENTS)?;
    let _icon = string(HAS_ICON_LOCATION)?;
    // Extra data blocks until the terminal one (size under 4) or the end.
    for _ in 0..64 {
        let Some(size) = r.u32(at).map(|s| s as usize) else {
            break;
        };
        if size < 8 {
            break;
        }
        let Some(block) = r.slice(at, size) else {
            break;
        };
        let signature = Reader(block).u32(4).unwrap_or(0);
        if signature == ENVIRONMENT_BLOCK && size == ENVIRONMENT_BLOCK_SIZE {
            link.environment_target = Reader(block)
                .slice(8 + 260, 520)
                .and_then(|wide| utf16(until_nul_wide(wide)))
                .filter(|t| !t.is_empty());
        }
        at = at.checked_add(size)?;
    }
    Some(link)
}

/// The LinkInfo's local base path and common path suffix, joined.
fn link_info_path(info: &[u8]) -> Option<String> {
    let r = Reader(info);
    let header = r.u32(4)? as usize;
    let flags = r.u32(8)?;
    if flags & VOLUME_AND_LOCAL_PATH == 0 {
        // Only a network share: never taken.
        return None;
    }
    let base_at = r.u32(16)? as usize;
    let suffix_at = r.u32(24)? as usize;
    // Text from `at` to its NUL: UTF-16, or the code page's.
    let wide_at = |at: usize| utf16(until_nul_wide(info.get(at..)?));
    let narrow_at = |at: usize| ansi(until_nul(info.get(at..)?));
    // Unicode offsets come with a header of 0x24 bytes or more (0: none).
    let (base_w, suffix_w) = match header >= 0x24 {
        true => (r.u32(28)? as usize, r.u32(32)? as usize),
        false => (0, 0),
    };
    let base = match base_w {
        0 => narrow_at(base_at)?,
        at => wide_at(at)?,
    };
    let suffix = match (suffix_w, suffix_at) {
        (0, 0) => String::new(),
        (0, at) => narrow_at(at)?,
        (at, _) => wide_at(at)?,
    };
    if base.is_empty() {
        return None;
    }
    if suffix.is_empty() {
        return Some(base);
    }
    let joint = if base.ends_with(['\\', '/']) {
        ""
    } else {
        "\\"
    };
    Some(format!("{base}{joint}{suffix}"))
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    &bytes[..end]
}

fn until_nul_wide(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .position(|&c| c == [0, 0])
        .map_or(bytes.len() & !1, |i| i * 2);
    &bytes[..end]
}

/// UTF-16 little-endian text; `None` when it is not valid.
fn utf16(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .collect();
    String::from_utf16(&units).ok()
}

/// Text in the system's code page. Plain ASCII is read here; anything
/// else is decoded by the system (Windows), or refused.
fn ansi(bytes: &[u8]) -> Option<String> {
    if bytes.is_ascii() {
        return String::from_utf8(bytes.to_vec()).ok();
    }
    super::ansi::decode(bytes)
}

/// Bounds-checked little-endian reads.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn slice(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.0.get(at..at.checked_add(len)?)
    }
    fn u16(&self, at: usize) -> Option<u16> {
        self.slice(at, 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&self, at: usize) -> Option<u32> {
        self.slice(at, 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}
