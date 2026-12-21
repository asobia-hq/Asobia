//! A program's icon picture, from its `RT_ICON` data, as a PNG file the
//! window can show, with the picture's main colour.
//!
//! An icon picture is either a PNG (the large ones, 256 px) or a DIB: a
//! `BITMAPINFOHEADER`, a palette for up to 8 bits per pixel, the colour
//! rows bottom up, then a 1-bit transparency mask. Both are decoded to RGBA
//! (PNG by the `png` crate, with a memory limit) and written again as a
//! plain RGBA PNG, so what reaches the window is always a small, simple
//! file made here, whatever the program held.

use std::io::Cursor;

/// The largest side of a picture taken (icons are 256 px at most; some
/// programs carry 512 or 1024).
const MAX_SIDE: u32 = 1024;
/// The most memory the PNG decoder may take for one picture.
const PNG_DECODE_LIMIT: usize = 8 * 1024 * 1024;

/// An icon ready for the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconImage {
    /// A PNG file's bytes: RGBA, 8 bits.
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// The picture's main colour, for the game's colour scheme; `None`
    /// when it has no colour (grey, or nearly all transparent).
    pub accent: Option<[u8; 3]>,
}

/// The first of the candidate pictures (best first) that decodes.
pub fn image(candidates: &[Vec<u8>]) -> Option<IconImage> {
    candidates.iter().find_map(|data| {
        let (width, height, rgba) = decode(data)?;
        if rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            return None;
        }
        Some(IconImage {
            png: encode_png(width, height, &rgba)?,
            width,
            height,
            accent: accent(&rgba),
        })
    })
}

/// RGBA pixels of one icon picture, top row first.
pub fn decode(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png(data)
    } else {
        decode_dib(data)
    }
}

fn decode_png(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: PNG_DECODE_LIMIT,
        },
    );
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = (reader.info().width, reader.info().height);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let mut buf = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buf).ok()?;
    let pixels = buf.get(..frame.buffer_size())?;
    let rgba = match frame.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        _ => return None,
    };
    (rgba.len() == (width * height * 4) as usize).then_some((width, height, rgba))
}

fn decode_dib(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u16_at = |at: usize| {
        data.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
    };
    let u32_at = |at: usize| {
        data.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    let header = u32_at(0)? as usize;
    if !(40..=124).contains(&header) {
        return None;
    }
    let width = i32::try_from(u32_at(4)?).ok()?;
    // The height counts the colour rows and the mask's.
    let height = i32::try_from(u32_at(8)?).ok()? / 2;
    let bits = u16_at(14)?;
    let compression = u32_at(16)?;
    let colours_used = u32_at(32)? as usize;
    if width <= 0 || height <= 0 || width as u32 > MAX_SIDE || height as u32 > MAX_SIDE {
        return None;
    }
    // BI_RGB, or BI_BITFIELDS with the usual masks for 32 bits.
    if !(compression == 0 || (compression == 3 && bits == 32)) {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    let palette_len = match bits {
        1 | 4 | 8 => match colours_used {
            0 => 1usize << bits,
            n if n <= 256 => n,
            _ => return None,
        },
        24 | 32 => 0,
        _ => return None,
    };
    let masks = if compression == 3 && header == 40 {
        12
    } else {
        0
    };
    let palette_at = header + masks;
    let palette = data.get(palette_at..palette_at + palette_len * 4)?;
    let stride = (w * usize::from(bits)).div_ceil(32) * 4;
    let pixels_at = palette_at + palette_len * 4;
    let pixels = data.get(pixels_at..pixels_at + stride * h)?;
    let mask_stride = w.div_ceil(32) * 4;
    let mask_at = pixels_at + stride * h;
    // Some 32-bit pictures leave the mask out.
    let mask = data.get(mask_at..mask_at + mask_stride * h);
    let mut rgba = vec![0u8; w * h * 4];
    let mut any_alpha = false;
    for y in 0..h {
        // Rows are stored bottom up.
        let row = &pixels[(h - 1 - y) * stride..][..stride];
        for x in 0..w {
            let [b, g, r, a] = match bits {
                32 => [row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]],
                24 => [row[x * 3], row[x * 3 + 1], row[x * 3 + 2], 255],
                _ => {
                    let per_byte = 8 / usize::from(bits);
                    let byte = row[x / per_byte];
                    let shift = 8 - usize::from(bits) * (x % per_byte + 1);
                    let index = usize::from((byte >> shift) & ((1u16 << bits) - 1) as u8);
                    let c = palette
                        .get(index * 4..index * 4 + 4)
                        .unwrap_or(&[0, 0, 0, 0]);
                    [c[0], c[1], c[2], 255]
                }
            };
            any_alpha |= bits == 32 && a != 0;
            let out = &mut rgba[(y * w + x) * 4..][..4];
            out.copy_from_slice(&[r, g, b, a]);
        }
    }
    // The mask says what is transparent where the pixels do not.
    if !any_alpha {
        let mask = mask?;
        for y in 0..h {
            let row = &mask[(h - 1 - y) * mask_stride..][..mask_stride];
            for x in 0..w {
                let transparent = row[x / 8] & (0x80 >> (x % 8)) != 0;
                rgba[(y * w + x) * 4 + 3] = if transparent { 0 } else { 255 };
            }
        }
    }
    Some((width as u32, height as u32, rgba))
}

/// A plain RGBA PNG.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(out)
}

/// The picture's main colour: of the pixels that are mostly opaque and
/// not near black, the hue that has the most colour (by saturation), and
/// the mean of its pixels. Grey pictures give `None`.
pub fn accent(rgba: &[u8]) -> Option<[u8; 3]> {
    const BINS: usize = 24;
    let mut weight = [0u64; BINS];
    let mut sums = [[0u64; 3]; BINS];
    let mut opaque = 0u64;
    let mut coloured = 0u64;
    for &[r, g, b, a] in rgba.as_chunks::<4>().0 {
        if a < 128 {
            continue;
        }
        opaque += 1;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let chroma = max - min;
        if max < 32 || chroma < 32 {
            continue;
        }
        coloured += 1;
        let bin = hue_bin(r, g, b, max, chroma, BINS);
        let w = u64::from(chroma);
        weight[bin] += w;
        for (sum, c) in sums[bin].iter_mut().zip([r, g, b]) {
            *sum += w * u64::from(c);
        }
    }
    // A few coloured pixels in a grey picture are not its colour.
    if opaque == 0 || coloured * 25 < opaque {
        return None;
    }
    let best = (0..BINS).max_by_key(|&i| weight[i])?;
    let w = weight[best].max(1);
    let [r, g, b] = sums[best].map(|s| u8::try_from(s / w).unwrap_or(255));
    Some([r, g, b])
}

fn hue_bin(r: u8, g: u8, b: u8, max: u8, chroma: u8, bins: usize) -> usize {
    let (r, g, b, c) = (f64::from(r), f64::from(g), f64::from(b), f64::from(chroma));
    let max = f64::from(max);
    let sector = if max == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if max == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    ((sector / 6.0 * bins as f64) as usize).min(bins - 1)
}
