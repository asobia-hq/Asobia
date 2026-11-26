//! Files for tests, built here: programs with version info and icons (a
//! minimal PE32+ with a resource section) and shortcuts (`.lnk` as
//! MS-SHLLINK lays them out). Used by this crate's tests and, with the
//! feature `test-support`, by other crates' (the daemon's). Never in a
//! release build.

pub fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

pub fn pad4(b: &mut Vec<u8>) {
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
}

/// One node of a version info (see `pe.rs`).
pub fn version_node(
    key: &str,
    text: Option<&str>,
    binary: Option<&[u8]>,
    children: &[Vec<u8>],
) -> Vec<u8> {
    let mut b = vec![0, 0, 0, 0, 0, 0];
    b.extend(utf16z(key));
    pad4(&mut b);
    let (value_len, kind) = match (text, binary) {
        (Some(t), _) => {
            b.extend(utf16z(t));
            (t.encode_utf16().count() + 1, 1u16)
        }
        (None, Some(bytes)) => {
            b.extend_from_slice(bytes);
            (bytes.len(), 0)
        }
        _ => (0, 1),
    };
    for child in children {
        pad4(&mut b);
        b.extend_from_slice(child);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b[2..4].copy_from_slice(&(value_len as u16).to_le_bytes());
    b[4..6].copy_from_slice(&kind.to_le_bytes());
    b
}

pub fn version_info(product: Option<&str>, description: Option<&str>) -> Vec<u8> {
    let mut strings = Vec::new();
    if let Some(p) = product {
        strings.push(version_node("ProductName", Some(p), None, &[]));
    }
    if let Some(d) = description {
        strings.push(version_node("FileDescription", Some(d), None, &[]));
    }
    let table = version_node("040904b0", None, None, &strings);
    let file_info = version_node("StringFileInfo", None, None, &[table]);
    let mut fixed = vec![0u8; 52];
    fixed[0..4].copy_from_slice(&0xFEEF_04BDu32.to_le_bytes());
    version_node("VS_VERSION_INFO", None, Some(&fixed), &[file_info])
}

/// A 32-bit DIB icon picture of one colour (BGRA order in the file), with
/// a transparent border of one pixel through its alpha.
pub fn dib32(side: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [40u32, side, side * 2] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1u16.to_le_bytes());
    b.extend(32u16.to_le_bytes());
    b.extend([0u8; 24]);
    for y in 0..side {
        for x in 0..side {
            let edge = x == 0 || y == 0 || x == side - 1 || y == side - 1;
            b.extend([rgb[2], rgb[1], rgb[0], if edge { 0 } else { 255 }]);
        }
    }
    b.extend(vec![0u8; (side.div_ceil(32) * 4 * side) as usize]);
    b
}

/// An 8-bit palettized DIB: a two-colour checker, with the mask making the
/// top row transparent.
pub fn dib8(side: u32, a: [u8; 3], c: [u8; 3]) -> Vec<u8> {
    let mut b = Vec::new();
    for v in [40u32, side, side * 2] {
        b.extend(v.to_le_bytes());
    }
    b.extend(1u16.to_le_bytes());
    b.extend(8u16.to_le_bytes());
    b.extend([0u8; 16]);
    b.extend(2u32.to_le_bytes()); // colours used
    b.extend([0u8; 4]);
    b.extend([a[2], a[1], a[0], 0, c[2], c[1], c[0], 0]);
    let stride = side.div_ceil(4) * 4;
    for y in 0..side {
        for x in 0..stride {
            b.push(if x < side { ((x + y) % 2) as u8 } else { 0 });
        }
    }
    let mask_stride = side.div_ceil(32) * 4;
    for y in 0..side {
        // Rows bottom up: the last stored row is the top one.
        let fill = if y == side - 1 { 0xFF } else { 0 };
        b.extend(vec![fill; mask_stride as usize]);
    }
    b
}

/// A group icon naming pictures `(id, side, bits, bytes)`.
pub fn group(entries: &[(u16, u32, u16, usize)]) -> Vec<u8> {
    let mut b = vec![0, 0, 1, 0];
    b.extend((entries.len() as u16).to_le_bytes());
    for &(id, side, bits, len) in entries {
        let s = if side >= 256 { 0 } else { side as u8 };
        b.extend([s, s, 0, 0]);
        b.extend(1u16.to_le_bytes());
        b.extend(bits.to_le_bytes());
        b.extend((len as u32).to_le_bytes());
        b.extend(id.to_le_bytes());
    }
    b
}

/// A minimal PE32+ program whose resource section holds `resources`
/// (type, id, data), each in language 0x409.
pub fn program_bytes(resources: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    const SECTION_RVA: u32 = 0x1000;
    const RAW_AT: usize = 0x400;
    let mut types: Vec<u32> = resources.iter().map(|r| r.0).collect();
    types.sort_unstable();
    types.dedup();
    // Layout: root, a name directory per type, a language directory per
    // resource, the data entries, then the data.
    let dir = |n: usize| 16 + 8 * n;
    let root_len = dir(types.len());
    let names_at: Vec<usize> = types
        .iter()
        .scan(root_len, |at, t| {
            let here = *at;
            *at += dir(resources.iter().filter(|r| r.0 == *t).count());
            Some(here)
        })
        .collect();
    let mut at = root_len
        + types
            .iter()
            .map(|t| dir(resources.iter().filter(|r| r.0 == *t).count()))
            .sum::<usize>();
    // Resources in the order of their types, then their ids.
    let mut order: Vec<usize> = (0..resources.len()).collect();
    order.sort_by_key(|&i| (resources[i].0, resources[i].1));
    let langs_at: Vec<usize> = order
        .iter()
        .map(|_| {
            let here = at;
            at += dir(1);
            here
        })
        .collect();
    let entries_at: Vec<usize> = order
        .iter()
        .map(|_| {
            let here = at;
            at += 16;
            here
        })
        .collect();
    let mut data_at = Vec::new();
    for &i in &order {
        at = (at + 3) & !3;
        data_at.push(at);
        at += resources[i].2.len();
    }
    let mut rsrc = vec![0u8; at];
    let put32 =
        |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
    let put_dir = |b: &mut Vec<u8>, at: usize, ids: &[(u32, u32)]| {
        b[at + 14..at + 16].copy_from_slice(&(ids.len() as u16).to_le_bytes());
        for (k, &(id, target)) in ids.iter().enumerate() {
            put32(b, at + 16 + k * 8, id);
            put32(b, at + 16 + k * 8 + 4, target);
        }
    };
    let root: Vec<(u32, u32)> = types
        .iter()
        .zip(&names_at)
        .map(|(&t, &n)| (t, n as u32 | 0x8000_0000))
        .collect();
    put_dir(&mut rsrc, 0, &root);
    for (ti, &t) in types.iter().enumerate() {
        let ids: Vec<(u32, u32)> = order
            .iter()
            .enumerate()
            .filter(|(_, i)| resources[**i].0 == t)
            .map(|(k, &i)| (resources[i].1, langs_at[k] as u32 | 0x8000_0000))
            .collect();
        put_dir(&mut rsrc, names_at[ti], &ids);
    }
    for (k, &i) in order.iter().enumerate() {
        put_dir(&mut rsrc, langs_at[k], &[(0x409, entries_at[k] as u32)]);
        put32(&mut rsrc, entries_at[k], SECTION_RVA + data_at[k] as u32);
        put32(&mut rsrc, entries_at[k] + 4, resources[i].2.len() as u32);
        rsrc[data_at[k]..data_at[k] + resources[i].2.len()].copy_from_slice(&resources[i].2);
    }
    let mut b = vec![0u8; RAW_AT];
    b[0..2].copy_from_slice(b"MZ");
    put32(&mut b, 0x3C, 0x40);
    b[0x40..0x44].copy_from_slice(b"PE\0\0");
    let coff = 0x44;
    b[coff..coff + 2].copy_from_slice(&0x8664u16.to_le_bytes());
    b[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
    b[coff + 16..coff + 18].copy_from_slice(&240u16.to_le_bytes());
    let opt = coff + 20;
    b[opt..opt + 2].copy_from_slice(&0x20Bu16.to_le_bytes());
    put32(&mut b, opt + 108, 16);
    put32(&mut b, opt + 112 + 16, SECTION_RVA);
    put32(&mut b, opt + 112 + 20, rsrc.len() as u32);
    let section = opt + 240;
    b[section..section + 5].copy_from_slice(b".rsrc");
    put32(&mut b, section + 8, rsrc.len() as u32);
    put32(&mut b, section + 12, SECTION_RVA);
    put32(&mut b, section + 16, rsrc.len() as u32);
    put32(&mut b, section + 20, RAW_AT as u32);
    b.extend(rsrc);
    b
}

/// A program with a version info and a red icon (48 and 16 px pictures).
pub fn red_game(product: Option<&str>, description: Option<&str>) -> Vec<u8> {
    let big = dib32(48, [200, 30, 40]);
    let small = dib32(16, [10, 10, 200]);
    program_bytes(&[
        (16, 1, version_info(product, description)),
        (
            14,
            1,
            group(&[(2, 16, 32, small.len()), (1, 48, 32, big.len())]),
        ),
        (3, 1, big),
        (3, 2, small),
    ])
}

/// A shortcut as MS-SHLLINK lays it out: LinkInfo with a local path (the
/// Unicode one), the given strings, an environment block when given.
pub struct LinkSpec<'a> {
    pub local_path: Option<&'a str>,
    pub relative: Option<&'a str>,
    pub working_dir: Option<&'a str>,
    pub arguments: Option<&'a str>,
    pub environment: Option<&'a str>,
    pub id_list: bool,
}

pub const NO_LINK: LinkSpec<'static> = LinkSpec {
    local_path: None,
    relative: None,
    working_dir: None,
    arguments: None,
    environment: None,
    id_list: false,
};

pub fn link_bytes(spec: &LinkSpec<'_>) -> Vec<u8> {
    let mut flags = 1u32 << 7; // IsUnicode
    let mut b = vec![0u8; 0x4C];
    b[0..4].copy_from_slice(&0x4Cu32.to_le_bytes());
    b[4..20].copy_from_slice(&[
        0x01, 0x14, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ]);
    if spec.id_list {
        flags |= 1;
        // One made-up shell item and the terminal one.
        b.extend(8u16.to_le_bytes());
        b.extend([4, 0, 0x1F, 0x50, 0, 0, 0, 0]);
    }
    if let Some(path) = spec.local_path {
        flags |= 1 << 1;
        let volume: Vec<u8> = [0x11u32, 3, 0x1234, 0x10]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .chain([0])
            .collect();
        let header = 0x24usize;
        let volume_at = header;
        let base_at = volume_at + volume.len();
        let suffix_at = base_at + 1; // "" (ANSI base left empty: the Unicode one counts)
        let base_w = suffix_at + 1;
        let wide = utf16z(path);
        let suffix_w = base_w + wide.len();
        let mut info = Vec::new();
        for v in [
            0u32,
            header as u32,
            1,
            volume_at as u32,
            base_at as u32,
            0,
            suffix_at as u32,
        ] {
            info.extend(v.to_le_bytes());
        }
        info.extend((base_w as u32).to_le_bytes());
        info.extend((suffix_w as u32).to_le_bytes());
        info.extend(volume);
        info.extend([0, 0]);
        info.extend(wide);
        info.extend([0, 0]);
        let len = info.len() as u32;
        info[0..4].copy_from_slice(&len.to_le_bytes());
        b.extend(info);
    }
    for (bit, text) in [
        (3, spec.relative),
        (4, spec.working_dir),
        (5, spec.arguments),
    ] {
        if let Some(t) = text {
            flags |= 1 << bit;
            b.extend((t.encode_utf16().count() as u16).to_le_bytes());
            b.extend(t.encode_utf16().flat_map(u16::to_le_bytes));
        }
    }
    if let Some(target) = spec.environment {
        let mut block = vec![0u8; 0x314];
        block[0..4].copy_from_slice(&0x314u32.to_le_bytes());
        block[4..8].copy_from_slice(&0xA000_0001u32.to_le_bytes());
        let wide = utf16z(target);
        block[8 + 260..8 + 260 + wide.len()].copy_from_slice(&wide);
        b.extend(block);
    }
    b.extend([0, 0, 0, 0]);
    b[20..24].copy_from_slice(&flags.to_le_bytes());
    b
}
