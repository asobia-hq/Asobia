//! The fake daemon's pictures for `game.media` (protocol 1.8): small PNGs it draws itself, so
//! the window can be tried without a network and without files from anywhere. Each is a
//! diagonal gradient of one hue with a light frame, so a crop or a stretch shows.
//!
//! The PNG is the plainest one: 4 bits per pixel with a 16-colour palette and stored (not
//! compressed) data, about 30 KB for a thumbnail and 260 KB for a full picture.
//!
//! Files go to `fake-media` inside the `ASOBIA_FAKE_COVERS` folder when that is set (the
//! smoke test's folder), else into a folder of the system's temporary files. A picture that
//! is already there is not drawn again.

use std::path::PathBuf;

use asobia_rpc::methods::tabs::MediaSize;

/// What a picture is: its number and its shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    /// Width and height of the full picture; the thumbnail is a third of it.
    pub w: u32,
    pub h: u32,
}

/// The size of the full picture and of its thumbnail.
const FULL_W: u32 = 960;
const THUMB_W: u32 = 320;

/// The hue (0 to 359) of picture `n`: neighbours differ a lot.
fn hue_of(n: u32) -> f32 {
    (n.wrapping_mul(67) % 360) as f32
}

/// 16 colours from dark to light of `hue`.
fn palette(hue: f32) -> [[u8; 3]; 16] {
    let mut out = [[0u8; 3]; 16];
    for (i, rgb) in out.iter_mut().enumerate() {
        let light = 0.18 + 0.7 * (i as f32 / 15.0);
        *rgb = hsl(hue, 0.55, light);
    }
    out
}

fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in bytes {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// A PNG of `w` x `h`, a gradient of `hue` with a light frame.
pub fn png(w: u32, h: u32, hue: f32) -> Vec<u8> {
    let row_bytes = (w as usize).div_ceil(2);
    let frame = (w / 40).max(2);
    let mut raw = Vec::with_capacity((row_bytes + 1) * h as usize);
    for y in 0..h {
        raw.push(0);
        let mut byte = 0u8;
        for x in 0..w {
            let on_frame = x < frame || y < frame || x >= w - frame || y >= h - frame;
            let index = if on_frame {
                15
            } else {
                (((x + y) * 14) / (w + h)).min(14) as u8
            };
            if x % 2 == 0 {
                byte = index << 4;
            } else {
                byte |= index;
            }
            if x % 2 == 1 || x == w - 1 {
                raw.push(byte);
            }
        }
    }
    // zlib: a header, stored blocks of at most 65535 bytes, the Adler-32 of the data.
    let mut z = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    while let Some(block) = blocks.next() {
        z.push(u8::from(blocks.peek().is_none()));
        z.extend_from_slice(&(block.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(block.len() as u16)).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut header = Vec::new();
    header.extend_from_slice(&w.to_be_bytes());
    header.extend_from_slice(&h.to_be_bytes());
    header.extend_from_slice(&[4, 3, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    chunk(&mut out, b"PLTE", &palette(hue).concat());
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

/// The folder the pictures go to.
fn folder() -> PathBuf {
    match std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty()) {
        Some(covers) => PathBuf::from(covers).join("fake-media"),
        None => std::env::temp_dir().join("asobia-fake-media"),
    }
}

/// The file of picture `key` (`s3`, `t1`) of shape `shape` in `size`, drawn when it is not
/// there yet; `None` when it cannot be written.
pub fn file(key: &str, n: u32, shape: Shape, size: MediaSize) -> Option<String> {
    let dir = folder();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!(
        "{key}-{}-{}x{}.png",
        size.as_str(),
        shape.w,
        shape.h
    ));
    if !path.is_file() {
        let width = match size {
            MediaSize::Thumb => THUMB_W,
            MediaSize::Full => FULL_W,
        };
        let height = (u64::from(width) * u64::from(shape.h) / u64::from(shape.w)).max(1) as u32;
        let draft = path.with_extension("draft");
        // The draft's name is predictable: a leftover (or a link put there) is taken away
        // first and the file is made new, never written through.
        let _ = std::fs::remove_file(&draft);
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&draft)
            .ok()?;
        std::io::Write::write_all(&mut file, &png(width, height, hue_of(n))).ok()?;
        drop(file);
        std::fs::rename(&draft, &path).ok()?;
    }
    path.to_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_png_has_its_signature_chunks_and_checksums() {
        let bytes = png(33, 5, 120.0);
        assert_eq!(
            &bytes[..8],
            &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        );
        // Walk the chunks: each CRC must match, the last one is IEND.
        let mut at = 8;
        let mut kinds = Vec::new();
        while at < bytes.len() {
            let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let body = &bytes[at + 4..at + 8 + len];
            let crc = u32::from_be_bytes(bytes[at + 8 + len..at + 12 + len].try_into().unwrap());
            assert_eq!(crc32(body), crc);
            kinds.push(String::from_utf8_lossy(&body[..4]).into_owned());
            at += 12 + len;
        }
        assert_eq!(kinds, ["IHDR", "PLTE", "IDAT", "IEND"]);
        // The sizes in the header.
        assert_eq!(&bytes[16..20], &33u32.to_be_bytes());
        assert_eq!(&bytes[20..24], &5u32.to_be_bytes());
    }

    #[test]
    fn a_leftover_draft_linked_to_another_file_is_not_written_through() {
        let shape = Shape { w: 16, h: 9 };
        let dir = folder();
        std::fs::create_dir_all(&dir).unwrap();
        let key = format!("linktest{}", std::process::id());
        let other = dir.join(format!("{key}-keep.txt"));
        std::fs::write(&other, "keep me").unwrap();
        let draft = dir.join(format!("{key}-thumb-16x9.draft"));
        let _ = std::fs::remove_file(&draft);
        std::fs::hard_link(&other, &draft).unwrap();
        let path = file(&key, 1, shape, MediaSize::Thumb).unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
        assert!(std::fs::read(&path).unwrap().starts_with(&[0x89, b'P']));
        let _ = std::fs::remove_file(&other);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn known_checksums() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn large_pictures_split_into_stored_blocks() {
        // 960 x 540 at 4 bits: more than one 65535-byte block.
        let bytes = png(960, 540, 10.0);
        assert!(
            bytes.len() > 250_000 && bytes.len() < 270_000,
            "{}",
            bytes.len()
        );
    }
}
